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
    /// Typed values, by option.
    values: HashMap<String, Vec<ValueKind>>,
    rules: Vec<Rule>,
    pub model: String,
}

/// Choices that exclude each other: option, and choice or "anything but off".
type Rule = Vec<(String, Option<String>)>;

/// How a rule names the custom paper size and other typed values.
const TYPED: &str = "Custom";

#[derive(Debug)]
struct PpdOption {
    key: String,
    name: String,
    group: String,
    /// Describes the hardware of this printer (extra trays, finishers). That
    /// is for the owner to set, not for a print job.
    hardware: bool,
    choices: Vec<Choice>,
}

impl PpdOption {
    fn typed(&self, setting: &str) -> bool {
        typed_value(setting).is_some() && !self.choices.iter().any(|c| c.id == setting)
    }
}

impl Ppd {
    pub fn parse(text: &str) -> Self {
        let mut ppd = Ppd::default();
        let mut group = (String::new(), false);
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
                "OpenGroup" => {
                    let (id, name) = split_translation(unquoted);
                    group = (name, id.starts_with("Installable"));
                }
                "CloseGroup" => group = Default::default(),
                "OpenUI" | "JCLOpenUI" => {
                    let (id, name) = split_translation(arg.trim_start_matches('*'));
                    open = Some(ppd.options.len());
                    ppd.options.push(PpdOption {
                        key: id,
                        name,
                        group: group.0.clone(),
                        hardware: group.1,
                        choices: vec![],
                    });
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
                "UIConstraints" | "NonUIConstraints" => ppd.add_rule(value),
                "cupsUIConstraints" => ppd.add_rule(unquoted),
                "HWMargins" => {
                    if let [a, b, c, d] = numbers(unquoted)[..] {
                        ppd.custom_margins = Some([a, b, c, d]);
                    }
                }
                _ => {
                    if let Some(k) = key.strip_prefix("ParamCustom") {
                        ppd.values.entry(k.into()).or_default().push(value_kind(value));
                    } else if let Some(k) = key.strip_prefix("Default") {
                        ppd.defaults.insert(k.to_string(), unquoted.split('/').next().unwrap_or_default().to_string());
                    } else if let Some(o) = open.map(|i| &mut ppd.options[i])
                        && o.key == key
                        && !arg.is_empty()
                    {
                        let (id, name) = split_translation(arg);
                        if o.choices.iter().all(|c| c.id != id) {
                            o.choices.push(Choice::new(id, name));
                        }
                    }
                }
            }
        }
        ppd
    }

    /// `*Duplex DuplexTumble *MediaType Transparency`
    fn add_rule(&mut self, text: &str) {
        let mut rule = Rule::new();
        for w in text.split_whitespace() {
            if let Some(o) = w.strip_prefix('*') {
                rule.push((o.into(), None));
            } else if let Some(last) = rule.last_mut() {
                last.1 = Some(w.into());
            }
        }
        for (o, c) in &mut rule {
            // "*CustomPageSize True" is the custom choice of PageSize.
            if let Some(real) = o.strip_prefix(TYPED).filter(|r| !r.is_empty()) {
                (*o, *c) = (real.into(), Some(TYPED.into()));
            }
            if o == "PageRegion" {
                *o = "PageSize".into();
            }
        }
        if rule.len() > 1 {
            self.rules.push(rule);
        }
    }

    /// Whether the driver refuses `key=choice` next to what else is selected.
    /// The second answer is true if only other hardware would change that.
    fn conflict(&self, key: &str, choice: &str, selected: &HashMap<&str, String>) -> (bool, bool) {
        let hit = |want: &Option<String>, have: &str| match want {
            Some(w) => w == have || (w == TYPED && typed_value(have).is_some()),
            None => !matches!(have, "None" | "False" | "Off" | ""),
        };
        let mut found = (false, false);
        for r in &self.rules {
            if !r.iter().any(|(o, c)| o == key && hit(c, choice)) {
                continue;
            }
            let mut others = r.iter().filter(|(o, _)| o != key).peekable();
            if others.peek().is_none() {
                continue;
            }
            let mut fixed = true;
            let all = others.all(|(o, c)| {
                fixed &= self.option(o).is_some_and(|o| o.hardware);
                selected.get(o.as_str()).is_some_and(|have| hit(c, have))
            });
            found = (found.0 || all, found.1 || (all && fixed));
        }
        found
    }

    /// The host's settings with the user's changes on top.
    fn selection(&self, s: &Settings) -> HashMap<&str, String> {
        let mut sel: HashMap<&str, String> = HashMap::new();
        for o in &self.options {
            if let Some(d) = self.defaults.get(&o.key) {
                sel.insert(&o.key, d.clone());
            }
        }
        for (k, v) in self.to_options(&s.features).0 {
            if let Some(o) = self.option(&k) {
                sel.insert(&o.key, v);
            }
        }
        if let Some(m) = &s.media {
            sel.insert("PageSize", self.all_caps().find_media(m).map_or_else(|| format!("{CUSTOM}size"), |m| m.id.clone()));
        }
        sel
    }

    /// What the user changed and the driver does not combine.
    pub fn conflicts(&self, s: &Settings) -> Vec<String> {
        let sel = self.selection(s);
        let mut out = Vec::new();
        for (k, v) in self.to_options(&s.features).0 {
            if let Some(o) = self.option(&k)
                && self.conflict(&k, &v, &sel).0
            {
                let v = o.choices.iter().find(|c| c.id == v).map_or("…", |c| &c.name);
                out.push(format!("{}: {v}", o.name));
            }
        }
        if s.media.is_some() && self.conflict("PageSize", &sel["PageSize"], &sel).0 {
            out.push("this paper size with the other settings".into());
        }
        out
    }

    /// What can be chosen next to these settings.
    pub fn caps_with(&self, s: &Settings) -> Caps {
        let mut caps = self.all_caps();
        let sel = self.selection(s);
        for f in &mut caps.features {
            let Some(o) = self.source(&f.id) else { continue };
            let native = |id: &str| self.native(&f.id, id);
            f.options.retain_mut(|c| {
                let Some(n) = native(&c.id) else { return true };
                let (blocked, never) = self.conflict(&o.key, &n, &sel);
                c.blocked = blocked;
                // What is set on the host stays visible in any case.
                !never || f.default.as_ref() == Some(&c.id)
            });
        }
        caps.features.retain(|f| f.options.len() > 1 || f.value.is_some());
        let default = self.default_of("PageSize");
        caps.media.retain_mut(|m| {
            let (blocked, never) = self.conflict("PageSize", &m.id, &sel);
            m.blocked = blocked;
            !never || default.as_ref() == Some(&m.id)
        });
        caps
    }

    pub fn caps(&self) -> Caps {
        self.caps_with(&Settings::default())
    }

    /// The driver option behind one of our features.
    fn source(&self, feature: &str) -> Option<&PpdOption> {
        match feature {
            f::COLOR => self.color().map(|c| c.0),
            f::DUPLEX => self.duplex(),
            f::TRAY => self.option("InputSlot"),
            f::MEDIA_TYPE => self.option("MediaType"),
            f::RESOLUTION => self.option("Resolution"),
            k => self.option(k.strip_prefix("ppd:")?),
        }
    }

    /// The driver's own name for one of our options.
    fn native(&self, feature: &str, option: &str) -> Option<String> {
        match feature {
            f::COLOR => {
                let (_, color, gray) = self.color()?;
                Some(if option == f::COLOR_OFF { gray } else { color })
            }
            f::DUPLEX => {
                let o = self.duplex()?;
                duplex_options(o).into_iter().find(|(ours, _)| ours.id == option).map(|(_, id)| id)
            }
            // The host does not tell typed defaults and typed changes apart.
            _ => Some(typed_value(option).filter(|_| !self.source(feature).is_some_and(|o| o.choices.iter().any(|c| c.id == option))).map_or_else(|| option.to_string(), |v| format!("{CUSTOM}{v}"))),
        }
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
    fn color(&self) -> Option<(&PpdOption, String, String)> {
        const KEYS: &[&str] = &[
            "ColorModel", "ColorMode", "SelectColor", "HPColorMode", "BRMonoColor", "CNColorMode", "XRXColor", "ARCMode",
            "OutputMode", "ProcessColorModel", "PageOutputColor", "HPColorOptions", "ColorOptions", "HPColorOutput",
            "FXColorMode", "ColorType", "Ink", "HPColorAsGray", "HPPJLColorAsGray", "HPPrintInGrayscale", "HPGrayscaleMode",
            "GrayscaleMode", "PrintoutMode", "BRPrintQuality",
        ];
        // The best kind of grey first.
        const GRAY: &[&str] = &[
            "gray", "grayscale", "greyscale", "grayscaleprint", "highquality", "high-quality", "devicegray", "cmgray", "black",
            "mono", "monochrome", "k", "bw", "blackandwhite", "fastgray", "blackinkonly", "black-only",
        ];
        const COLOR: &[&str] = &[
            "rgb", "color", "colour", "cmyk", "cmy", "kcmy", "cmy+k", "fullcolor", "colorprint", "colorsmart", "devicergb",
            "cmcolor", "rgb16", "normalcolor", "contone", "auto", "fullsetofinks", "none", "off", "false",
        ];
        for key in KEYS {
            let Some(o) = self.option(key) else { continue };
            let current = self.defaults.get(*key).filter(|d| o.choices.iter().any(|c| c.id == **d));
            // "Normal" and "Normal.Gray"
            let base = current.map(|c| c.strip_suffix(".Gray").unwrap_or(c)).unwrap_or("Normal");
            let has = |id: &str| o.choices.iter().any(|c| c.id == id);
            if has(base) && has(&format!("{base}.Gray")) {
                return Some((o, base.into(), format!("{base}.Gray")));
            }
            // "Print colour as grey": yes or no
            let yes_no = key.contains("AsGray");
            if yes_no && let Some(yes) = ["True", "Yes"].into_iter().find(|c| has(c)) {
                return Some((o, if yes == "True" { "False" } else { "No" }.into(), yes.into()));
            }
            let find = |words: &[&str]| {
                words.iter().find_map(|w| o.choices.iter().find(|c| c.id.to_lowercase() == *w)).map(|c| c.id.clone())
            };
            if let (Some(g), Some(c)) = (find(GRAY), find(COLOR)) {
                // Keep the host's own way of printing in colour or in grey.
                return Some(match current {
                    Some(d) if GRAY.contains(&d.to_lowercase().as_str()) => (o, c, d.clone()),
                    Some(d) => (o, d.clone(), g),
                    None => (o, c, g),
                });
            }
        }
        None
    }

    /// Everything the driver lists, without looking at what goes together.
    fn all_caps(&self) -> Caps {
        let mut caps = Caps { max_copies: 9999, ..Default::default() };
        if let Some((o, _, gray)) = self.color() {
            caps.features.push(Feature {
                id: f::COLOR.into(),
                name: "Color".into(),
                group: FeatureGroup::Color,
                section: o.group.clone(),
                options: vec![Choice::new(f::COLOR_ON, "Color"), Choice::new(f::COLOR_OFF, "Black and white")],
                default: self
                    .default_of(&o.key)
                    .map(|d| if d == gray { f::COLOR_OFF.into() } else { f::COLOR_ON.into() }),
                value: None,
            });
        }
        for o in self.options.iter().filter(|o| !o.hardware) {
            let (id, group) = match o.key.as_str() {
                "PageSize" | "PageRegion" | "Collate" | "Copies" | "JCLCopies" => continue,
                "InputSlot" => (f::TRAY.to_string(), FeatureGroup::Paper),
                "MediaType" => (f::MEDIA_TYPE.to_string(), FeatureGroup::Paper),
                "Resolution" => (f::RESOLUTION.to_string(), FeatureGroup::Quality),
                k if self.duplex().is_some_and(|d| d.key == k) => (f::DUPLEX.to_string(), FeatureGroup::Layout),
                k if self.color().is_some_and(|c| c.0.key == k) && o.choices.len() <= 2 => continue,
                k => (format!("ppd:{k}"), group_of(k, &o.group)),
            };
            let value = match self.values.get(&o.key).map(Vec::as_slice) {
                Some([one]) if *one != ValueKind::Unknown => Some(one.clone()),
                _ => None,
            };
            let (options, default) = if id == f::DUPLEX {
                let list = duplex_options(o);
                let d = self.default_of(&o.key);
                let d = list.iter().find(|(_, native)| Some(native) == d.as_ref()).map(|(c, _)| c.id.clone());
                (list.into_iter().map(|(c, _)| c).collect(), d)
            } else {
                let secret = matches!(value, Some(ValueKind::Text { secret: true, .. }));
                // A PIN saved on the host is used, but not told to anyone.
                let d = self.default_of(&o.key).filter(|d| !(secret && o.typed(d)));
                (o.choices.clone(), d)
            };
            if options.len() < 2 && value.is_none() {
                continue;
            }
            let mut f = Feature { id, name: o.name.clone(), group, section: o.group.clone(), options, value, default };
            // Some drivers name a default that they do not list.
            f.default = f.default.filter(|d| f.options.iter().any(|o| o.id == *d) || typed_value(d).is_some());
            caps.features.push(f);
        }

        let um = |pt: f64| (pt * UM_PER_PT).round() as u32;
        if let Some(o) = self.option("PageSize") {
            for c in &o.choices {
                if let Some(&(w, h)) = self.papers.get(&c.id)
                    && w > 0.0
                    && h > 0.0
                {
                    caps.media.push(Media { id: c.id.clone(), name: c.name.clone(), w_um: um(w), h_um: um(h), blocked: false });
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
        let caps = self.all_caps();
        // Driver-specific settings go first so that the plain ones win.
        let (std, vendor): (Vec<_>, Vec<_>) = features.iter().partition(|(k, _)| !k.starts_with("ppd:"));
        for (k, v) in vendor.into_iter().chain(std) {
            if k == f::COLLATE {
                continue; // CUPS sorts the copies itself
            }
            let pair = self.source(k).filter(|_| caps.has_option(k, v)).zip(self.native(k, v));
            let Some((o, v)) = pair else {
                let v = if v.starts_with(SECRET) { "…" } else { v };
                refused.push(format!("{k}={v}"));
                continue;
            };
            out.retain(|(k, _): &(String, String)| *k != o.key);
            out.push((o.key.clone(), v));
        }
        (out, refused)
    }
}

/// The two-sided choices with the driver's name for each. What only this
/// driver has, such as a booklet, keeps its own name.
fn duplex_options(o: &PpdOption) -> Vec<(Choice, String)> {
    let mut out: Vec<(Choice, String)> = Vec::new();
    for c in &o.choices {
        let id = duplex_std(&c.id).filter(|id| out.iter().all(|(x, _)| x.id != *id)).unwrap_or(&c.id);
        out.push((Choice::new(id, &c.name), c.id.clone()));
    }
    out
}

/// `1 int 0 100`: order, type, smallest, largest.
fn value_kind(def: &str) -> ValueKind {
    let p: Vec<&str> = def.split_whitespace().collect();
    let [_, kind, min, max] = p[..] else { return ValueKind::Unknown };
    let (Ok(min), Ok(max)) = (min.parse::<f64>(), max.parse::<f64>()) else { return ValueKind::Unknown };
    let text = |digits, secret| ValueKind::Text { min: min.max(0.0) as u32, max: max.max(0.0) as u32, digits, secret };
    match kind {
        "int" => ValueKind::Number { min, max, whole: true, unit: String::new() },
        "real" | "curve" | "invcurve" => ValueKind::Number { min, max, whole: false, unit: String::new() },
        "points" => ValueKind::Number { min, max, whole: false, unit: "pt".into() },
        "string" => text(false, false),
        "password" => text(false, true),
        "passcode" => text(true, true),
        _ => ValueKind::Unknown,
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
*AcmeStaple Saddle/Booklet staple: ""
*CloseUI: *AcmeStaple
*OpenUI *UserCode/User Code: PickOne
*DefaultUserCode: None
*UserCode None/None: ""
*CloseUI: *UserCode
*CustomUserCode True/Custom: ""
*ParamCustomUserCode UserCode: 1 passcode 1 8
*OpenGroup: InstallableOptions/Installed
*OpenUI *Finisher/Finisher: PickOne
*DefaultFinisher: Small
*Finisher None/None: ""
*Finisher Small/Small: ""
*Finisher Big/Big: ""
*CloseUI: *Finisher
*CloseGroup: InstallableOptions
*UIConstraints: *Finisher Small *AcmeStaple Saddle
*UIConstraints: *AcmeStaple Saddle *Finisher Small
*UIConstraints: *AcmeStaple *PageSize Letter
*UIConstraints: *PageSize Letter *AcmeStaple
*NonUIConstraints: *CustomPageSize True *Duplex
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
    fn only_what_this_printer_can_do_is_offered() {
        let p = Ppd::parse(SAMPLE);
        let set = |k: &str, v: &str| Settings { features: [(k.to_string(), v.to_string())].into(), ..Default::default() };
        let c = p.caps();
        // Hardware is not a print setting, and what it lacks is not offered.
        assert!(c.feature("ppd:Finisher").is_none());
        assert!(!c.has_option("ppd:AcmeStaple", "Saddle"));
        assert!(c.media.iter().all(|m| !m.blocked));
        let stapled = set("ppd:AcmeStaple", "TopLeft");
        assert!(c.media.len() == 2 && p.caps_with(&stapled).media[1].blocked);
        assert_eq!(p.conflicts(&stapled), Vec::<String>::new());
        let both = Settings { media: Some(MediaSize::mm(215.9, 279.4)), ..stapled };
        assert_eq!(p.conflicts(&both).len(), 2);
        // The host prints two-sided, which it cannot on a custom size.
        let custom = Settings { media: Some(MediaSize::mm(80.0, 200.0)), ..Default::default() };
        assert_eq!(p.conflicts(&custom).len(), 1);
        assert!(p.caps_with(&custom).feature("duplex").unwrap().options[1].blocked);

        let code = c.feature("ppd:UserCode").unwrap();
        assert!(code.accepts("Secret.1234") && !code.accepts("Secret.x"));
        let (o, refused) = p.to_options(&set("ppd:UserCode", "Secret.1234").features);
        assert_eq!((o, refused.len()), (vec![("UserCode".to_string(), "Custom.1234".to_string())], 0));
        assert_eq!(p.to_options(&set("ppd:UserCode", "Secret.123456789").features).1, ["ppd:UserCode=…"]);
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
