//! What a printer can do, as told by the driver on the host.
//!
//! The host's driver is the only authority. Clients show what is listed here
//! and send back only what the user changed.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Feature identifiers that every client understands. Anything else is a
/// driver-specific feature and is passed through untouched.
pub mod std_feature {
    /// Options: [`COLOR_ON`], [`COLOR_OFF`].
    pub const COLOR: &str = "color";
    pub const COLOR_ON: &str = "color";
    pub const COLOR_OFF: &str = "mono";
    /// Options: [`ONE_SIDED`], [`LONG_EDGE`], [`SHORT_EDGE`].
    pub const DUPLEX: &str = "duplex";
    pub const ONE_SIDED: &str = "one-sided";
    pub const LONG_EDGE: &str = "long-edge";
    pub const SHORT_EDGE: &str = "short-edge";
    /// Paper source.
    pub const TRAY: &str = "tray";
    /// Paper kind: plain, glossy, …
    pub const MEDIA_TYPE: &str = "media-type";
    /// Options are written `600x600` (dpi).
    pub const RESOLUTION: &str = "resolution";
    /// Options: `on`, `off`.
    pub const COLLATE: &str = "collate";
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FeatureGroup {
    Color,
    Paper,
    Layout,
    Quality,
    Finishing,
    #[default]
    #[serde(other)]
    Other,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    /// As the driver calls it.
    pub name: String,
    /// The driver does not combine it with what is selected now.
    #[serde(default, skip_serializing_if = "is_false")]
    pub blocked: bool,
}

impl Choice {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self { id: id.into(), name: name.into(), blocked: false }
    }
}

/// Marks a value typed by the user, as opposed to an option's id.
pub const CUSTOM: &str = "Custom.";
/// The same for a value that must not be shown again: a PIN, a password.
pub const SECRET: &str = "Secret.";

/// The typed value inside a feature's setting, if it is one.
pub fn typed_value(setting: &str) -> Option<&str> {
    setting.strip_prefix(CUSTOM).or_else(|| setting.strip_prefix(SECRET))
}

/// A setting that takes a typed value: a darkness, a user code, a PIN.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ValueKind {
    Number {
        min: f64,
        max: f64,
        /// Whole numbers only.
        #[serde(default)]
        whole: bool,
        #[serde(default)]
        unit: String,
    },
    Text {
        min: u32,
        max: u32,
        #[serde(default)]
        digits: bool,
        /// Sent with [`SECRET`] and never shown in lists.
        #[serde(default)]
        secret: bool,
    },
    #[serde(other)]
    Unknown,
}

impl ValueKind {
    pub fn prefix(&self) -> &'static str {
        if matches!(self, Self::Text { secret: true, .. }) { SECRET } else { CUSTOM }
    }

    pub fn accepts(&self, v: &str) -> bool {
        match self {
            Self::Number { min, max, whole, .. } => {
                v.parse::<f64>().is_ok_and(|n| n >= *min && n <= *max && (!whole || n.fract() == 0.0))
            }
            Self::Text { min, max, digits, .. } => {
                let n = v.chars().count();
                n >= *min as usize
                    && n <= *max as usize
                    && !v.chars().any(char::is_control)
                    && (!digits || v.bytes().all(|b| b.is_ascii_digit()))
            }
            Self::Unknown => false,
        }
    }
}

/// One setting of the printer driver with the values it accepts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Feature {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub group: FeatureGroup,
    /// The driver's own heading for it, if it has headings.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub section: String,
    #[serde(default)]
    pub options: Vec<Choice>,
    /// Set if a value can be typed, besides or instead of the options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<ValueKind>,
    /// The value currently saved on the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

impl Feature {
    /// Whether a setting is one of the options, or a proper typed value.
    pub fn accepts(&self, setting: &str) -> bool {
        self.options.iter().any(|o| o.id == setting)
            || self.value.as_ref().is_some_and(|k| setting.strip_prefix(k.prefix()).is_some_and(|v| k.accepts(v)))
    }
}

/// A paper size. Lengths are micrometres.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub id: String,
    pub name: String,
    pub w_um: u32,
    pub h_um: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub blocked: bool,
}

/// The range of sizes the driver accepts besides its named papers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomMedia {
    pub min_w_um: u32,
    pub max_w_um: u32,
    pub min_h_um: u32,
    pub max_h_um: u32,
}

impl CustomMedia {
    /// Checks a size in either orientation and returns it the way round the
    /// printer takes it.
    pub fn fit(&self, w_um: u32, h_um: u32) -> Option<(u32, u32)> {
        // Half a millimetre of slack absorbs rounding between units.
        const SLACK: u32 = 500;
        let ok = |w: u32, h: u32| {
            w + SLACK >= self.min_w_um
                && w <= self.max_w_um + SLACK
                && h + SLACK >= self.min_h_um
                && h <= self.max_h_um + SLACK
        };
        let clamp = |w: u32, h: u32| {
            (
                w.clamp(self.min_w_um, self.max_w_um),
                h.clamp(self.min_h_um, self.max_h_um),
            )
        };
        if ok(w_um, h_um) {
            Some(clamp(w_um, h_um))
        } else if ok(h_um, w_um) {
            Some(clamp(h_um, w_um))
        } else {
            None
        }
    }
}

/// Driver settings saved on the host under a name, made in the vendor's own
/// settings window. Clients can pick one without knowing what is inside.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Caps {
    pub features: Vec<Feature>,
    pub media: Vec<Media>,
    /// Paper selected on the host.
    pub default_media: Option<MediaSize>,
    pub custom_media: Option<CustomMedia>,
    pub max_copies: u32,
    /// Smallest unprintable margins: left, top, right, bottom.
    pub margins_um: [u32; 4],
    pub presets: Vec<Preset>,
}

impl Caps {
    pub fn feature(&self, id: &str) -> Option<&Feature> {
        self.features.iter().find(|f| f.id == id)
    }

    pub fn has_option(&self, feature: &str, option: &str) -> bool {
        self.feature(feature).is_some_and(|f| f.accepts(option))
    }

    /// The named paper that matches a size within one millimetre, in either
    /// orientation.
    pub fn find_media(&self, size: &MediaSize) -> Option<&Media> {
        const TOL: u32 = 1_000;
        let near = |a: u32, b: u32| a.abs_diff(b) <= TOL;
        self.media
            .iter()
            .filter(|m| {
                (near(m.w_um, size.w_um) && near(m.h_um, size.h_um))
                    || (near(m.h_um, size.w_um) && near(m.w_um, size.h_um))
            })
            // Drivers list variants ("A4 borderless") with the same size. The
            // exact name wins, then the first entry.
            .min_by_key(|m| size.name.as_deref() != Some(m.name.as_str()))
    }

    /// Explains why a paper size cannot be used, or `None` if it can.
    pub fn media_problem(&self, size: &MediaSize) -> Option<String> {
        if self.find_media(size).is_some() {
            return None;
        }
        let mm = |um: u32| um as f64 / 1000.0;
        match &self.custom_media {
            Some(c) if c.fit(size.w_um, size.h_um).is_some() => None,
            Some(c) => Some(format!(
                "{:.0} × {:.0} mm is outside the printer's range ({:.0}–{:.0} × {:.0}–{:.0} mm)",
                mm(size.w_um),
                mm(size.h_um),
                mm(c.min_w_um),
                mm(c.max_w_um),
                mm(c.min_h_um),
                mm(c.max_h_um)
            )),
            None => Some(format!(
                "this printer's driver does not accept custom paper sizes ({:.0} × {:.0} mm)",
                mm(size.w_um),
                mm(size.h_um)
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PrinterState {
    Ready,
    Printing,
    Offline,
    PaperOut,
    PaperJam,
    Paused,
    Attention,
    #[default]
    #[serde(other)]
    Unknown,
}

/// A printer installed on a host.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrinterInfo {
    pub id: String,
    pub name: String,
    pub model: String,
    pub port: String,
    pub connection: String,
    pub location: String,
    pub is_default: bool,
    pub state: PrinterState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaSize {
    pub w_um: u32,
    pub h_um: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl MediaSize {
    pub fn mm(w: f64, h: f64) -> Self {
        Self {
            w_um: (w * 1000.0).round() as u32,
            h_um: (h * 1000.0).round() as u32,
            name: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scaling {
    /// Same size when the page matches the paper, otherwise shrink to fit.
    #[default]
    Auto,
    /// Never resize.
    Actual,
    /// Enlarge or shrink to the printable area.
    Fit,
    /// Cover the whole sheet, cropping what does not fit.
    Fill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Orientation {
    Portrait,
    Landscape,
}

/// What the user asked for. Every missing value means "as set on the host".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copies: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaSize>,
    /// Use the document's own page size as the paper size (labels, receipts).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub media_from_document: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orientation: Option<Orientation>,
    pub scaling: Scaling,
    /// For example `1-3,7`. Empty means every page.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pages: String,
    /// Feature id → option id, only for what differs from the host.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub features: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
}

impl Settings {
    /// For showing and logging: without PINs and passwords.
    pub fn without_secrets(mut self) -> Settings {
        for v in self.features.values_mut().filter(|v| v.starts_with(SECRET)) {
            *v = format!("{SECRET}••••");
        }
        self
    }

    /// Lays `over` on top of `self`; anything set in `over` wins.
    pub fn merged_with(&self, over: &Settings) -> Settings {
        let mut out = self.clone();
        out.copies = over.copies.or(out.copies);
        if over.media.is_some() || over.media_from_document {
            out.media = over.media.clone();
            out.media_from_document = over.media_from_document;
        }
        out.orientation = over.orientation.or(out.orientation);
        if over.scaling != Scaling::Auto {
            out.scaling = over.scaling;
        }
        if !over.pages.is_empty() {
            out.pages = over.pages.clone();
        }
        out.features
            .extend(over.features.iter().map(|(k, v)| (k.clone(), v.clone())));
        if over.preset.is_some() {
            out.preset = over.preset.clone();
        }
        out
    }
}

/// Turns `1-3,7` into zero-based page indexes. Pages past the end are ignored.
pub fn parse_pages(spec: &str, count: usize) -> anyhow::Result<Vec<usize>> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Ok((0..count).collect());
    }
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (from, to) = match part.split_once('-') {
            Some((a, b)) => {
                let a = if a.trim().is_empty() { 1 } else { a.trim().parse()? };
                let b = if b.trim().is_empty() { count } else { b.trim().parse()? };
                (a, b)
            }
            None => {
                let n: usize = part.parse()?;
                (n, n)
            }
        };
        anyhow::ensure!(from >= 1 && from <= to, "invalid page range “{part}”");
        out.extend((from - 1)..to.min(count));
    }
    anyhow::ensure!(!out.is_empty(), "no page matches “{spec}”");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> Caps {
        Caps {
            media: vec![
                Media { id: "9".into(), name: "A4".into(), w_um: 210_000, h_um: 297_000, ..Default::default() },
                Media { id: "300".into(), name: "A4 borderless".into(), w_um: 210_000, h_um: 297_000, ..Default::default() },
            ],
            custom_media: Some(CustomMedia {
                min_w_um: 50_000,
                max_w_um: 216_000,
                min_h_um: 80_000,
                max_h_um: 1_200_000,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn media_is_matched_by_size_then_name() {
        let c = caps();
        assert_eq!(c.find_media(&MediaSize::mm(210.0, 297.0)).unwrap().id, "9");
        assert_eq!(c.find_media(&MediaSize::mm(297.0, 210.0)).unwrap().id, "9");
        let named = MediaSize { name: Some("A4 borderless".into()), ..MediaSize::mm(210.0, 297.0) };
        assert_eq!(c.find_media(&named).unwrap().id, "300");
        assert!(c.find_media(&MediaSize::mm(80.0, 200.0)).is_none());
    }

    #[test]
    fn custom_media_is_checked_against_the_driver_range() {
        let c = caps();
        assert_eq!(c.media_problem(&MediaSize::mm(80.0, 200.0)), None);
        // Wider than the printer, but it fits when turned.
        assert_eq!(
            c.custom_media.unwrap().fit(300_000, 100_000),
            Some((100_000, 300_000))
        );
        assert!(c.media_problem(&MediaSize::mm(20.0, 20.0)).unwrap().contains("range"));
        let none = Caps { custom_media: None, ..c };
        assert!(none.media_problem(&MediaSize::mm(80.0, 200.0)).unwrap().contains("custom"));
    }

    #[test]
    fn only_changes_override_the_defaults() {
        let base = Settings {
            copies: Some(2),
            media: Some(MediaSize::mm(210.0, 297.0)),
            features: [("color".to_string(), "mono".to_string())].into(),
            ..Default::default()
        };
        let over = Settings {
            features: [("duplex".to_string(), "long-edge".to_string())].into(),
            ..Default::default()
        };
        let m = base.merged_with(&over);
        assert_eq!(m.copies, Some(2));
        assert_eq!(m.features.len(), 2);
        assert!(m.media.is_some());
        let doc = base.merged_with(&Settings { media_from_document: true, ..Default::default() });
        assert!(doc.media.is_none() && doc.media_from_document);
    }

    #[test]
    fn untouched_settings_serialize_to_almost_nothing() {
        let s = serde_json::to_string(&Settings::default()).unwrap();
        assert_eq!(s, r#"{"scaling":"auto"}"#);
        assert_eq!(serde_json::from_str::<Settings>("{}").unwrap(), Settings::default());
    }

    #[test]
    fn typed_values_are_checked_and_secrets_hidden() {
        let pin = Feature {
            id: "ppd:PIN".into(),
            options: vec![Choice::new("None", "None")],
            value: Some(ValueKind::Text { min: 4, max: 8, digits: true, secret: true }),
            ..Default::default()
        };
        assert!(pin.accepts("None") && pin.accepts("Secret.1234"));
        assert!(!pin.accepts("Custom.1234") && !pin.accepts("Secret.12") && !pin.accepts("Secret.12a4") && !pin.accepts("1234"));
        let n = ValueKind::Number { min: -5.0, max: 30.0, whole: true, unit: String::new() };
        assert!(n.accepts("-5") && n.accepts("30") && !n.accepts("31") && !n.accepts("1.5") && !n.accepts("NaN"));
        let s = Settings { features: [("ppd:PIN".into(), "Secret.1234".into())].into(), ..Default::default() };
        assert!(!format!("{:?}", s.without_secrets()).contains("1234"));
    }

    #[test]
    fn page_ranges() {
        assert_eq!(parse_pages("", 3).unwrap(), [0, 1, 2]);
        assert_eq!(parse_pages("1-2, 5", 9).unwrap(), [0, 1, 4]);
        assert_eq!(parse_pages("3-", 4).unwrap(), [2, 3]);
        assert_eq!(parse_pages("2-99", 3).unwrap(), [1, 2]);
        assert!(parse_pages("0", 3).is_err());
        assert!(parse_pages("9", 3).is_err());
        assert!(parse_pages("x", 3).is_err());
    }

    #[test]
    fn unknown_values_from_newer_versions_are_accepted() {
        let p: PrinterInfo = serde_json::from_str(r#"{"id":"a","state":"on-fire","extra":1}"#).unwrap();
        assert_eq!(p.state, PrinterState::Unknown);
    }
}
