//! Reads the printer description (PPD) that CUPS keeps for every queue.

use jambatan_core::std_feature as f;
use jambatan_core::*;
use std::collections::{BTreeMap, HashMap};

const UM_PER_PT: f64 = 25_400.0 / 72.0;

#[derive(Default, Debug)]
pub struct Ppd {
    options: Vec<PpdOption>,
    defaults: HashMap<String, String>,
    papers: HashMap<String, (f64, f64)>,
    areas: HashMap<String, [f64; 4]>,
    custom_w: Option<(f64, f64)>,
    custom_h: Option<(f64, f64)>,
    custom_margins: Option<[f64; 4]>,
    pub model: String,
}

#[derive(Debug)]
struct PpdOption {
    key: String,
    name: String,
    group: String,
    choices: Vec<Choice>,
}

impl Ppd {
    pub fn parse(text: &str) -> Self {
        let mut ppd = Ppd::default();
        let mut group = String::new();
        let mut open: Option<usize> = None;
        for line in text.lines() {
            let Some(rest) = line.strip_prefix('*') else { continue };
            if rest.starts_with('%') {
                continue;
            }
            let Some((head, value)) = rest.split_once(':') else {
                continue;
            };
            let value = value.trim();
            let unquoted = value.trim_matches('"').trim();
            let (key, arg) = match head.trim().split_once(char::is_whitespace) {
                Some((k, a)) => (k, a.trim()),
                None => (head.trim(), ""),
            };
            match key {
                "NickName" => ppd.model = unquoted.to_string(),
                "OpenGroup" => group = split_translation(unquoted).1,
                "CloseGroup" => group.clear(),
                "OpenUI" | "JCLOpenUI" => {
                    let (id, name) = split_translation(arg.trim_start_matches('*'));
                    open = Some(ppd.options.len());
                    ppd.options.push(PpdOption { key: id, name, group: group.clone(), choices: vec![] });
                }
                "CloseUI" | "JCLCloseUI" => open = None,
                "PaperDimension" => {
                    if let [w, h] = numbers(unquoted)[..] {
                        ppd.papers.insert(split_translation(arg).0, (w, h));
                    }
                }
                "ImageableArea" => {
                    if let [a, b, c, d] = numbers(unquoted)[..] {
                        ppd.areas.insert(split_translation(arg).0, [a, b, c, d]);
                    }
                }
                "ParamCustomPageSize" => {
                    // "Width: 1 points 72 612"
                    let what = split_translation(arg).0;
                    let parts: Vec<&str> = value.split_whitespace().collect();
                    if let [_, "points", min, max] = parts[..]
                        && let (Ok(min), Ok(max)) = (min.parse(), max.parse())
                    {
                        match what.as_str() {
                            "Width" => ppd.custom_w = Some((min, max)),
                            "Height" => ppd.custom_h = Some((min, max)),
                            _ => {}
                        }
                    }
                }
                "HWMargins" => {
                    if let [a, b, c, d] = numbers(unquoted)[..] {
                        ppd.custom_margins = Some([a, b, c, d]);
                    }
                }
                _ => {
                    if let Some(k) = key.strip_prefix("Default") {
                        ppd.defaults.insert(k.to_string(), unquoted.to_string());
                    } else if let Some(o) = open.map(|i| &mut ppd.options[i])
                        && o.key == key
                        && !arg.is_empty()
                    {
                        let (id, name) = split_translation(arg);
                        o.choices.push(Choice { id, name });
                    }
                }
            }
        }
        ppd
    }

    fn option(&self, key: &str) -> Option<&PpdOption> {
        self.options.iter().find(|o| o.key == key)
    }

    fn default_of(&self, key: &str) -> Option<String> {
        self.defaults.get(key).cloned()
    }

    fn duplex(&self) -> Option<&PpdOption> {
        ["Duplex", "JCLDuplex", "EFDuplex", "KD03Duplex", "ARDuplex"]
            .iter()
            .find_map(|k| self.option(k))
    }

    /// The option that switches between colour and black, with the choice for
    /// each.
    fn color(&self) -> Option<(&PpdOption, &str, &str)> {
        for key in ["ColorModel", "ColorMode", "SelectColor", "HPColorMode", "BRMonoColor", "CNColorMode", "XRXColor", "ARCMode", "OutputMode"] {
            let Some(o) = self.option(key) else { continue };
            let find = |words: &[&str]| {
                o.choices
                    .iter()
                    .find(|c| {
                        let id = c.id.to_lowercase();
                        words.iter().any(|w| id == *w)
                    })
                    .map(|c| c.id.as_str())
            };
            let gray = find(&["gray", "grayscale", "greyscale", "black", "mono", "monochrome", "k", "fastgray", "devicegray", "blackandwhite", "cmgray", "bw"]);
            let color = find(&["rgb", "cmyk", "color", "colour", "cmy", "kcmy", "fullcolor", "devicergb", "cmcolor", "rgb16", "auto"]);
            if let (Some(g), Some(c)) = (gray, color) {
                // Keep the host's own colour choice as "colour" if it has one.
                let current = self.defaults.get(key).filter(|d| *d != g && o.choices.iter().any(|x| x.id == **d));
                return Some((o, current.map_or(c, |d| d.as_str()), g));
            }
        }
        None
    }

    pub fn caps(&self) -> Caps {
        let mut caps = Caps { max_copies: 9999, ..Default::default() };
        if let Some((o, _, gray)) = self.color() {
            caps.features.push(Feature {
                id: f::COLOR.into(),
                name: "Color".into(),
                group: FeatureGroup::Color,
                options: vec![
                    Choice { id: f::COLOR_ON.into(), name: "Color".into() },
                    Choice { id: f::COLOR_OFF.into(), name: "Black and white".into() },
                ],
                default: self
                    .default_of(&o.key)
                    .map(|d| if d == gray { f::COLOR_OFF.into() } else { f::COLOR_ON.into() }),
            });
        }
        if let Some(o) = self.duplex() {
            let options: Vec<Choice> = o
                .choices
                .iter()
                .filter_map(|c| Some(Choice { id: duplex_std(&c.id)?.into(), name: c.name.clone() }))
                .collect();
            if options.len() > 1 {
                caps.features.push(Feature {
                    id: f::DUPLEX.into(),
                    name: o.name.clone(),
                    group: FeatureGroup::Layout,
                    options,
                    default: self.default_of(&o.key).and_then(|d| duplex_std(&d)).map(Into::into),
                });
            }
        }
        for o in &self.options {
            let (id, group) = match o.key.as_str() {
                "PageSize" | "PageRegion" | "Collate" => continue,
                "InputSlot" => (f::TRAY.to_string(), FeatureGroup::Paper),
                "MediaType" => (f::MEDIA_TYPE.to_string(), FeatureGroup::Paper),
                "Resolution" => (f::RESOLUTION.to_string(), FeatureGroup::Quality),
                k => {
                    if self.duplex().is_some_and(|d| d.key == k) {
                        continue;
                    }
                    if self.color().is_some_and(|c| c.0.key == k) && o.choices.len() <= 2 {
                        continue;
                    }
                    (format!("ppd:{k}"), group_of(k, &o.group))
                }
            };
            if o.choices.len() < 2 {
                continue;
            }
            caps.features.push(Feature {
                id,
                name: o.name.clone(),
                group,
                options: o.choices.clone(),
                default: self.default_of(&o.key),
            });
        }

        let um = |pt: f64| (pt * UM_PER_PT).round() as u32;
        if let Some(o) = self.option("PageSize") {
            for c in &o.choices {
                if let Some(&(w, h)) = self.papers.get(&c.id)
                    && w > 0.0
                    && h > 0.0
                {
                    caps.media.push(Media { id: c.id.clone(), name: c.name.clone(), w_um: um(w), h_um: um(h) });
                }
            }
        }
        let default = self.default_of("PageSize").unwrap_or_default();
        caps.default_media = caps
            .media
            .iter()
            .find(|m| m.id == default)
            .map(|m| MediaSize { w_um: m.w_um, h_um: m.h_um, name: Some(m.name.clone()) })
            .or_else(|| custom_size(&default));
        if let (Some(w), Some(h)) = (self.custom_w, self.custom_h)
            && w.1 > w.0
            && h.1 > h.0
        {
            caps.custom_media = Some(CustomMedia { min_w_um: um(w.0), max_w_um: um(w.1), min_h_um: um(h.0), max_h_um: um(h.1) });
        }
        // PPD lengths count from the bottom left.
        caps.margins_um = match (self.papers.get(&default), self.areas.get(&default)) {
            (Some(&(w, h)), Some(&[l, b, r, t])) => [l, h - t, w - r, b].map(|v| um(v.max(0.0))),
            _ => self.custom_margins.map_or([0; 4], |[l, b, r, t]| [l, t, r, b].map(um)),
        };
        caps
    }

    /// Turns the user's changes into `option=choice` pairs for this queue.
    /// The second list names what the driver does not have.
    pub fn to_options(&self, features: &BTreeMap<String, String>) -> (Vec<(String, String)>, Vec<String>) {
        let mut out = Vec::new();
        let mut refused = Vec::new();
        let caps = self.caps();
        // Driver-specific settings go first so that the plain ones win.
        let (std, vendor): (Vec<_>, Vec<_>) = features.iter().partition(|(k, _)| !k.starts_with("ppd:"));
        for (k, v) in vendor.into_iter().chain(std) {
            if !caps.has_option(k, v) {
                refused.push(format!("{k}={v}"));
                continue;
            }
            let pair = match k.as_str() {
                f::COLOR => self.color().map(|(o, color, gray)| {
                    (o.key.clone(), if v == f::COLOR_OFF { gray } else { color }.to_string())
                }),
                f::DUPLEX => self.duplex().and_then(|o| {
                    let c = o.choices.iter().find(|c| duplex_std(&c.id) == Some(v))?;
                    Some((o.key.clone(), c.id.clone()))
                }),
                f::TRAY => Some(("InputSlot".into(), v.clone())),
                f::MEDIA_TYPE => Some(("MediaType".into(), v.clone())),
                f::RESOLUTION => Some(("Resolution".into(), v.clone())),
                k => k.strip_prefix("ppd:").map(|k| (k.to_string(), v.clone())),
            };
            if let Some((k, v)) = pair {
                out.retain(|(o, _): &(String, String)| *o != k);
                out.push((k, v));
            }
        }
        (out, refused)
    }
}

fn duplex_std(choice: &str) -> Option<&'static str> {
    Some(match choice {
        "None" | "Off" | "False" | "Simplex" => f::ONE_SIDED,
        "DuplexNoTumble" | "LongEdge" => f::LONG_EDGE,
        "DuplexTumble" | "ShortEdge" => f::SHORT_EDGE,
        _ => return None,
    })
}

fn group_of(key: &str, group: &str) -> FeatureGroup {
    let k = format!("{key} {group}").to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| k.contains(w));
    if has(&["color", "colour", "ink", "tone", "bright", "contrast", "satur", "icc", "gamma"]) {
        FeatureGroup::Color
    } else if has(&["staple", "punch", "fold", "bind", "cut", "output", "finish", "tray"]) {
        FeatureGroup::Finishing
    } else if has(&["quality", "resol", "econo", "draft", "density"]) {
        FeatureGroup::Quality
    } else if has(&["media", "paper", "slot", "feed"]) {
        FeatureGroup::Paper
    } else {
        FeatureGroup::Other
    }
}

/// A saved default such as `Custom.80x200mm`.
fn custom_size(name: &str) -> Option<MediaSize> {
    let s = name.strip_prefix("Custom.")?;
    let (s, unit) = [("mm", 1_000.0), ("cm", 10_000.0), ("in", 25_400.0), ("pt", UM_PER_PT)]
        .iter()
        .find_map(|(u, k)| Some((s.strip_suffix(u)?, *k)))
        .unwrap_or((s, UM_PER_PT));
    let (w, h) = s.split_once('x')?;
    let n = |v: &str| Some((v.parse::<f64>().ok()? * unit).round() as u32);
    Some(MediaSize { w_um: n(w)?, h_um: n(h)?, name: None })
}

/// `Choice/Human name` → id and name, decoding `<hex>` in the name.
fn split_translation(s: &str) -> (String, String) {
    let s = s.trim();
    match s.split_once('/') {
        Some((id, name)) if !name.trim().is_empty() => (id.trim().into(), decode_hex(name.trim())),
        Some((id, _)) => (id.trim().into(), id.trim().into()),
        None => (s.into(), s.into()),
    }
}

fn decode_hex(s: &str) -> String {
    let mut out: Vec<u8> = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        let Some(len) = rest[i..].find('>') else { break };
        out.extend(rest[..i].bytes());
        let hex: String = rest[i + 1..i + len].split_whitespace().collect();
        match data_from_hex(&hex) {
            Some(b) => out.extend(b),
            None => out.extend(rest[i..=i + len].bytes()),
        }
        rest = &rest[i + len + 1..];
    }
    out.extend(rest.bytes());
    String::from_utf8_lossy(&out).into_owned()
}

fn data_from_hex(h: &str) -> Option<Vec<u8>> {
    if h.is_empty() || !h.len().is_multiple_of(2) || !h.is_ascii() {
        return None;
    }
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok()).collect()
}

fn numbers(s: &str) -> Vec<f64> {
    s.split_whitespace().filter_map(|n| n.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"*PPD-Adobe: "4.3"
*NickName: "Acme Color 9000"
*OpenGroup: General/General Settings
*OpenUI *PageSize/Paper Size: PickOne
*OrderDependency: 10 AnySetup *PageSize
*DefaultPageSize: A4
*PageSize A4/A4 210x297mm: "<</PageSize[595 842]>>setpagedevice"
*PageSize Letter/US Letter: "x"
*CloseUI: *PageSize
*DefaultPaperDimension: A4
*PaperDimension A4/A4: "595 842"
*PaperDimension Letter/US Letter: "612 792"
*ImageableArea A4/A4: "12 14 583 822"
*VariablePaperSize: True
*ParamCustomPageSize Width: 1 points 142 612
*ParamCustomPageSize Height: 2 points 227 3401
*HWMargins: 12 14 12 20
*OpenUI *ColorModel/Color Mode: PickOne
*DefaultColorModel: RGB
*ColorModel Gray/Grayscale: "x"
*ColorModel RGB/Color: "x"
*CloseUI: *ColorModel
*OpenUI *Duplex/2-Sided: PickOne
*DefaultDuplex: DuplexNoTumble
*Duplex None/Off: ""
*Duplex DuplexNoTumble/Long<20>Edge: ""
*Duplex DuplexTumble/Short Edge: ""
*CloseUI: *Duplex
*CloseGroup: General
*OpenUI *AcmeStaple/Staple: PickOne
*DefaultAcmeStaple: Off
*AcmeStaple Off/Off: ""
*AcmeStaple TopLeft/Top Left: ""
*CloseUI: *AcmeStaple
"#;

    #[test]
    fn capabilities_follow_the_ppd() {
        let p = Ppd::parse(SAMPLE);
        let c = p.caps();
        assert_eq!(p.model, "Acme Color 9000");
        assert_eq!(c.feature("color").unwrap().default.as_deref(), Some("color"));
        let d = c.feature("duplex").unwrap();
        assert_eq!(d.default.as_deref(), Some("long-edge"));
        assert_eq!(d.options[1].name, "Long Edge");
        let staple = c.feature("ppd:AcmeStaple").unwrap();
        assert_eq!(staple.group, FeatureGroup::Finishing);
        assert_eq!(c.media.len(), 2);
        assert_eq!(c.default_media.as_ref().unwrap().name.as_deref(), Some("A4 210x297mm"));
        assert!(c.default_media.as_ref().unwrap().w_um.abs_diff(210_000) < 300);
        let custom = c.custom_media.unwrap();
        assert!(custom.fit(80_000, 1_000_000).is_some());
        assert!(custom.fit(20_000, 20_000).is_none());
        assert_eq!(c.margins_um[1], 7056); // 842 − 822 points at the top
    }

    #[test]
    fn changes_become_queue_options() {
        let p = Ppd::parse(SAMPLE);
        let want = [("color", "mono"), ("duplex", "short-edge"), ("ppd:AcmeStaple", "TopLeft"), ("ppd:Nope", "1")]
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .into();
        let (o, refused) = p.to_options(&want);
        assert!(o.contains(&("ColorModel".into(), "Gray".into())));
        assert!(o.contains(&("Duplex".into(), "DuplexTumble".into())));
        assert!(o.contains(&("AcmeStaple".into(), "TopLeft".into())));
        assert_eq!(refused, ["ppd:Nope=1"]);
    }

    #[test]
    fn saved_custom_size_is_understood() {
        assert_eq!(custom_size("Custom.80x200mm"), Some(MediaSize::mm(80.0, 200.0)));
        assert_eq!(custom_size("Custom.72x144").unwrap().h_um, 50_800);
        assert_eq!(custom_size("A4"), None);
    }
}
