//! The link inside the QR code.

use anyhow::{Context, Result};
use data_encoding::BASE32_NOPAD;
use serde::{Deserialize, Serialize};

const PREFIX: &str = "jambatan://pair/";

/// Everything a new device needs to reach a host for the first time.
///
/// The host's public key is what identifies it. The addresses are hints and
/// may be wrong a minute later.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PairingLink {
    /// Public key of the host.
    #[serde(rename = "k")]
    pub host_id: String,
    /// One-time secret that proves the user saw this code.
    #[serde(rename = "s", default)]
    pub secret: String,
    #[serde(rename = "n", default)]
    pub name: String,
    #[serde(rename = "r", default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(rename = "a", default, skip_serializing_if = "Vec::is_empty")]
    pub addrs: Vec<String>,
}

impl PairingLink {
    pub fn to_link(&self) -> String {
        let json = serde_json::to_vec(self).expect("plain data always serializes");
        format!("{PREFIX}{}", BASE32_NOPAD.encode(&json).to_ascii_lowercase())
    }

    /// Accepts the link in any letter case, with stray spaces or line breaks
    /// from copying.
    pub fn parse(text: &str) -> Result<Self> {
        let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        let t = t.to_ascii_lowercase();
        let body = t.strip_prefix(PREFIX).unwrap_or(&t);
        let raw = BASE32_NOPAD
            .decode(body.trim_end_matches('/').to_ascii_uppercase().as_bytes())
            .ok()
            .context("this is not a Jambatan pairing code")?;
        serde_json::from_slice(&raw).context("this pairing code is damaged")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_survives_copying() {
        let l = PairingLink {
            host_id: "ab".repeat(32),
            secret: "s3cret".into(),
            name: "PC Kedai".into(),
            relay: None,
            addrs: vec!["192.168.1.5:47631".into()],
        };
        let s = l.to_link();
        assert_eq!(PairingLink::parse(&s).unwrap(), l);
        let messy = format!("  {}\n{} ", &s[..40], &s[40..].to_uppercase());
        assert_eq!(PairingLink::parse(&messy).unwrap(), l);
        assert!(PairingLink::parse("https://example.com").is_err());
        assert!(PairingLink::parse("").is_err());
    }
}
