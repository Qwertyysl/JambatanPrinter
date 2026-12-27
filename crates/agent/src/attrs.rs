//! What a printer can do, in the words of IPP, and job settings back into
//! ours.
//!
//! Printing systems send every setting with every job, also those that the
//! user never touched. Only values that differ from the announced defaults
//! are passed on, so that the settings of the host stay in charge.

use ipp::attribute::IppAttribute;
use ipp::value::IppValue;
use jambatan_core::std_feature as f;
use jambatan_core::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Attrs = Vec<IppAttribute>;

pub fn int(v: i32) -> IppValue {
    IppValue::Integer(v)
}
pub fn en(v: i32) -> IppValue {
    IppValue::Enum(v)
}
pub fn yes(v: bool) -> IppValue {
    IppValue::Boolean(v)
}
pub fn kw(v: &str) -> IppValue {
    IppValue::new_keyword(v).unwrap_or(IppValue::NoValue)
}
pub fn text(v: &str) -> IppValue {
    IppValue::new_text_without_language(cut(v, 1023)).unwrap_or(IppValue::NoValue)
}
pub fn name(v: &str) -> IppValue {
    IppValue::new_name_without_language(cut(v, 255)).unwrap_or(IppValue::NoValue)
}
pub fn uri(v: &str) -> IppValue {
    IppValue::new_uri(v).unwrap_or(IppValue::NoValue)
}
fn mime(v: &str) -> IppValue {
    IppValue::new_mime_media_type(v).unwrap_or(IppValue::NoValue)
}
fn range(min: i32, max: i32) -> IppValue {
    IppValue::RangeOfInteger { min, max }
}
fn dpi(v: i32) -> IppValue {
    IppValue::Resolution { cross_feed: v, feed: v, units: 3 }
}
fn cut(v: &str, max: usize) -> &str {
    let mut n = v.len().min(max);
    while !v.is_char_boundary(n) {
        n -= 1;
    }
    &v[..n]
}
pub fn list(v: impl IntoIterator<Item = IppValue>) -> IppValue {
    let mut v: Vec<_> = v.into_iter().collect();
    if v.len() == 1 { v.remove(0) } else { IppValue::Array(v) }
}
fn col<const N: usize>(v: [(&str, IppValue); N]) -> IppValue {
    IppValue::Collection(v.into_iter().map(|(k, v)| (k.try_into().expect("short names"), v)).collect::<BTreeMap<_, _>>())
}

/// Lower case words joined by hyphens, as IPP keywords want.
fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = cut(&out, 60).trim_end_matches('-').to_string();
    if out.is_empty() { "option".into() } else { out }
}

/// Options of a feature with a distinct keyword for each.
fn keywords(feature: &Feature) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for (i, o) in feature.options.iter().enumerate() {
        let mut k = slug(&o.name);
        if k.starts_with("auto") {
            k = "auto".into();
        }
        if feature.id == f::MEDIA_TYPE && k.starts_with("plain") {
            k = "stationery".into();
        }
        if out.iter().any(|(have, _)| *have == k) {
            k = format!("{k}-{}", i + 1);
        }
        out.push((k, o.id.clone()));
    }
    out
}

/// Sizes with a name in the PWG standard (PWG 5101.1), in micrometres.
const NAMED: &[(&str, u32, u32)] = &[
    ("iso_a2_420x594mm", 420_000, 594_000),
    ("iso_a3_297x420mm", 297_000, 420_000),
    ("iso_a4_210x297mm", 210_000, 297_000),
    ("iso_a5_148x210mm", 148_000, 210_000),
    ("iso_a6_105x148mm", 105_000, 148_000),
    ("iso_a7_74x105mm", 74_000, 105_000),
    ("iso_b4_250x353mm", 250_000, 353_000),
    ("iso_b5_176x250mm", 176_000, 250_000),
    ("iso_c5_162x229mm", 162_000, 229_000),
    ("iso_c6_114x162mm", 114_000, 162_000),
    ("iso_dl_110x220mm", 110_000, 220_000),
    ("jis_b4_257x364mm", 257_000, 364_000),
    ("jis_b5_182x257mm", 182_000, 257_000),
    ("jpn_hagaki_100x148mm", 100_000, 148_000),
    ("na_letter_8.5x11in", 215_900, 279_400),
    ("na_legal_8.5x14in", 215_900, 355_600),
    ("na_ledger_11x17in", 279_400, 431_800),
    ("na_executive_7.25x10.5in", 184_150, 266_700),
    ("na_invoice_5.5x8.5in", 139_700, 215_900),
    ("na_foolscap_8.5x13in", 215_900, 330_200),
    ("na_number-10_4.125x9.5in", 104_775, 241_300),
    ("na_index-4x6_4x6in", 101_600, 152_400),
    ("na_5x7_5x7in", 127_000, 177_800),
    ("oe_photo-l_3.5x5in", 88_900, 127_000),
];

fn near(a: u32, b: u32) -> bool {
    a.abs_diff(b) <= 500
}

fn mm(um: u32) -> String {
    let s = format!("{:.2}", um as f64 / 1000.0);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The self-describing name of a paper size.
pub fn media_name(title: &str, w: u32, h: u32) -> String {
    match NAMED.iter().find(|n| near(n.1, w) && near(n.2, h)) {
        Some(n) => n.0.to_string(),
        None => format!("custom_{}_{}x{}mm", slug(title), mm(w), mm(h)),
    }
}

/// Reads the size from the end of a self-describing name.
fn media_size(name: &str) -> Option<(u32, u32)> {
    let dims = name.rsplit('_').next()?;
    let (dims, unit) = match (dims.strip_suffix("mm"), dims.strip_suffix("in")) {
        (Some(d), _) => (d, 1000.0),
        (_, Some(d)) => (d, 25400.0),
        _ => return None,
    };
    let (w, h) = dims.split_once('x')?;
    let um = |s: &str| s.parse::<f64>().ok().filter(|v| (0.0..10_000.0).contains(v)).map(|v| (v * unit).round() as u32);
    Some((um(w)?, um(h)?))
}

/// The values that a printing system sends when the user chose nothing. Kept
/// from the moment a printer was added, because that is when the system noted
/// them. The host may change its own settings later and still be followed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Defaults {
    pub color: String,
    pub sides: String,
    pub w_um: u32,
    pub h_um: u32,
    pub tray: Option<String>,
    pub media_type: Option<String>,
    pub copies: u32,
}

/// What the printing system is told, and what its answers are compared with.
pub struct Offer {
    caps: Caps,
    color_modes: Vec<&'static str>,
    color_default: &'static str,
    sides: Vec<&'static str>,
    sides_default: &'static str,
    trays: Vec<(String, String)>,
    types: Vec<(String, String)>,
    media: Vec<(String, u32, u32)>,
    /// Name, width, height.
    media_default: (String, u32, u32),
    copies: u32,
}

impl Offer {
    /// `own` are the settings that the user of this computer saved for the
    /// printer; they count as defaults here.
    ///
    /// `sizes` are papers that the user wants to find in every program. Some
    /// systems show only papers with a name and no range to choose from.
    pub fn new(caps: &Caps, own: &Settings, sizes: &[MediaSize]) -> Self {
        let chosen = |id: &str| -> Option<String> {
            own.features.get(id).cloned().or_else(|| caps.feature(id).and_then(|x| x.default.clone()))
        };
        // Without a word from the driver we cannot know that it has no
        // colour; sending colour is the safe choice.
        let only_mono = caps.feature(f::COLOR).is_some() && !caps.has_option(f::COLOR, f::COLOR_ON);
        let color_modes = if only_mono { vec!["monochrome"] } else { vec!["auto", "color", "monochrome"] };
        let mono = only_mono || chosen(f::COLOR).is_some_and(|c| c == f::COLOR_OFF);
        let mut sides = vec!["one-sided"];
        for (id, k) in [(f::LONG_EDGE, "two-sided-long-edge"), (f::SHORT_EDGE, "two-sided-short-edge")] {
            if caps.has_option(f::DUPLEX, id) {
                sides.push(k);
            }
        }
        let sides_default = match chosen(f::DUPLEX).as_deref() {
            Some(f::LONG_EDGE) => "two-sided-long-edge",
            Some(f::SHORT_EDGE) => "two-sided-short-edge",
            _ => "one-sided",
        };
        let mut media: Vec<(String, u32, u32)> = vec![];
        for m in &caps.media {
            let n = media_name(&m.name, m.w_um, m.h_um);
            if media.iter().all(|x| x.0 != n) {
                media.push((n, m.w_um, m.h_um));
            }
        }
        for s in sizes.iter().filter(|s| caps.media_problem(s).is_none()) {
            let n = media_name(s.name.as_deref().unwrap_or("custom"), s.w_um, s.h_um);
            if media.iter().all(|x| !(near(x.1, s.w_um) && near(x.2, s.h_um))) {
                media.push((n, s.w_um, s.h_um));
            }
        }
        let d = own.media.as_ref().or(caps.default_media.as_ref()).map_or((210_000, 297_000, ""), |d| {
            (d.w_um, d.h_um, d.name.as_deref().unwrap_or("default"))
        });
        let media_default = media
            .iter()
            .find(|m| near(m.1, d.0) && near(m.2, d.1))
            .cloned()
            .unwrap_or_else(|| (media_name(d.2, d.0, d.1), d.0, d.1));
        if !media.contains(&media_default) {
            media.insert(0, media_default.clone());
        }
        Self {
            color_modes,
            color_default: if only_mono || mono { "monochrome" } else { "color" },
            sides_default: if sides.contains(&sides_default) { sides_default } else { "one-sided" },
            sides,
            trays: caps.feature(f::TRAY).map(keywords).unwrap_or_default(),
            types: caps.feature(f::MEDIA_TYPE).map(keywords).unwrap_or_default(),
            media,
            media_default,
            copies: own.copies.unwrap_or(1),
            caps: caps.clone(),
        }
    }

    fn default_of(&self, id: &str, words: &[(String, String)]) -> Option<String> {
        let d = self.caps.feature(id)?.default.as_ref()?;
        words.iter().find(|(_, o)| o == d).map(|(k, _)| k.clone())
    }

    /// Changes whenever the printing system should read the printer anew.
    pub fn mark(&self) -> String {
        let all = (&self.color_modes, &self.sides, &self.trays, &self.types, &self.media, self.defaults());
        blake3::hash(format!("{all:?}").as_bytes()).to_hex()[..16].to_string()
    }

    pub fn defaults(&self) -> Defaults {
        Defaults {
            color: self.color_default.into(),
            sides: self.sides_default.into(),
            w_um: self.media_default.1,
            h_um: self.media_default.2,
            tray: self.default_of(f::TRAY, &self.trays),
            media_type: self.default_of(f::MEDIA_TYPE, &self.types),
            copies: self.copies,
        }
    }

    fn media_col(&self, w: IppValue, h: IppValue) -> IppValue {
        let [l, t, r, b] = self.caps.margins_um.map(|m| int((m / 10) as i32));
        col([
            ("media-size", col([("x-dimension", w), ("y-dimension", h)])),
            ("media-left-margin", l),
            ("media-top-margin", t),
            ("media-right-margin", r),
            ("media-bottom-margin", b),
        ])
    }

    pub fn attributes(&self) -> Attrs {
        let mut a: Attrs = vec![];
        let mut add = |n: &str, v: IppValue| a.push(IppAttribute::with_name(n, v).expect("short names"));
        let hundredths = |um: u32| int((um as f64 / 10.0).round() as i32);
        let kws = |v: &[&str]| list(v.iter().map(|k| kw(k)));

        // Documents.
        add("document-format-supported", list(["application/pdf", "image/pwg-raster", "image/jpeg", "image/png", "application/octet-stream"].map(mime)));
        add("document-format-default", mime("application/pdf"));
        add("compression-supported", kw("none"));
        add("pdf-versions-supported", kws(&["adobe-1.3", "adobe-1.4", "adobe-1.5", "adobe-1.6", "iso-32000-1_2008"]));
        add("pdl-override-supported", kw("attempted"));
        add("pwg-raster-document-resolution-supported", list([dpi(300), dpi(600)]));
        add("pwg-raster-document-sheet-back", kw("normal"));
        let color = self.color_modes.len() > 1;
        add("pwg-raster-document-type-supported", if color { kws(&["sgray_8", "srgb_8"]) } else { kw("sgray_8") });

        // Paper.
        let mut names: Vec<IppValue> = self.media.iter().map(|m| kw(&m.0)).collect();
        let mut sizes: Vec<IppValue> =
            self.media.iter().map(|m| col([("x-dimension", hundredths(m.1)), ("y-dimension", hundredths(m.2))])).collect();
        let mut cols: Vec<IppValue> = self.media.iter().map(|m| self.media_col(hundredths(m.1), hundredths(m.2))).collect();
        if let Some(c) = &self.caps.custom_media {
            names.push(kw(&format!("custom_min_{}x{}mm", mm(c.min_w_um), mm(c.min_h_um))));
            names.push(kw(&format!("custom_max_{}x{}mm", mm(c.max_w_um), mm(c.max_h_um))));
            let r = |a: u32, b: u32| range(a.div_ceil(10) as i32, (b / 10) as i32);
            let (w, h) = (r(c.min_w_um, c.max_w_um), r(c.min_h_um, c.max_h_um));
            sizes.push(col([("x-dimension", w.clone()), ("y-dimension", h.clone())]));
            cols.push(self.media_col(w, h));
        }
        let d = &self.media_default;
        let default_col = self.media_col(hundredths(d.1), hundredths(d.2));
        add("media-supported", list(names));
        add("media-default", kw(&d.0));
        add("media-ready", kw(&d.0));
        add("media-size-supported", list(sizes));
        add("media-col-database", list(cols));
        add("media-col-default", default_col.clone());
        add("media-col-ready", default_col);
        add(
            "media-col-supported",
            kws(&["media-size", "media-left-margin", "media-top-margin", "media-right-margin", "media-bottom-margin", "media-source", "media-type"]),
        );
        for (i, side) in ["left", "top", "right", "bottom"].iter().enumerate() {
            add(&format!("media-{side}-margin-supported"), int((self.caps.margins_um[i] / 10) as i32));
        }
        for (what, id, words) in [("media-source", f::TRAY, &self.trays), ("media-type", f::MEDIA_TYPE, &self.types)] {
            if words.is_empty() {
                add(&format!("{what}-supported"), kw(if id == f::TRAY { "auto" } else { "stationery" }));
            } else {
                add(&format!("{what}-supported"), list(words.iter().map(|w| kw(&w.0))));
                if let Some(d) = self.default_of(id, words) {
                    add(&format!("{what}-default"), kw(&d));
                }
            }
        }

        // Everything else.
        add("color-supported", yes(color));
        add("print-color-mode-supported", kws(&self.color_modes));
        add("print-color-mode-default", kw(self.color_default));
        add("sides-supported", kws(&self.sides));
        add("sides-default", kw(self.sides_default));
        add("copies-supported", range(1, self.caps.max_copies.clamp(1, 9999) as i32));
        add("copies-default", int(self.copies as i32));
        add("multiple-document-handling-supported", kws(&["separate-documents-collated-copies"]));
        add("multiple-document-handling-default", kw("separate-documents-collated-copies"));
        add("finishings-supported", en(3));
        add("finishings-default", en(3));
        add("orientation-requested-supported", list([en(3), en(4), en(5), en(6)]));
        add("orientation-requested-default", IppValue::NoValue);
        add("output-bin-supported", kw("face-down"));
        add("output-bin-default", kw("face-down"));
        add("page-ranges-supported", yes(true));
        add("print-quality-supported", en(4));
        add("print-quality-default", en(4));
        add("print-content-optimize-supported", kw("auto"));
        add("print-content-optimize-default", kw("auto"));
        add("print-rendering-intent-supported", kw("auto"));
        add("print-rendering-intent-default", kw("auto"));
        add("print-scaling-supported", kws(&["auto", "auto-fit", "fill", "fit", "none"]));
        add("print-scaling-default", kw("auto"));
        add("printer-resolution-supported", list([dpi(300), dpi(600)]));
        add("printer-resolution-default", dpi(600));
        add("overrides-supported", kws(&["document-number", "pages"]));
        a
    }

    /// Settings from a job's attributes, without what the user left alone.
    pub fn settings(&self, attrs: &[IppAttribute], pdf: bool, untouched: &Defaults) -> Settings {
        let mut s = Settings::default();
        let get = |n: &str| attrs.iter().find(|a| a.name().as_str() == n).map(|a| a.value());
        if let Some(IppValue::Integer(c)) = get("copies")
            && *c as u32 != untouched.copies
        {
            s.copies = Some((*c).max(1) as u32);
        }
        if let Some(m) = get("print-color-mode").and_then(word) {
            let mono = matches!(m, "monochrome" | "auto-monochrome" | "process-monochrome" | "bi-level");
            // Without such a switch in the driver we can still draw in grey.
            if m != "auto" && mono != (untouched.color == "monochrome") && (mono || self.caps.feature(f::COLOR).is_some()) {
                s.features.insert(f::COLOR.into(), if mono { f::COLOR_OFF } else { f::COLOR_ON }.into());
            }
        }
        if let Some(m) = get("sides").and_then(word)
            && m != untouched.sides
            && self.sides.contains(&m)
            && self.sides.len() > 1
        {
            let v = match m {
                "two-sided-long-edge" => f::LONG_EDGE,
                "two-sided-short-edge" => f::SHORT_EDGE,
                _ => f::ONE_SIDED,
            };
            s.features.insert(f::DUPLEX.into(), v.into());
        }
        let mut size = get("media").and_then(word).and_then(media_size);
        if let Some(IppValue::Collection(c)) = get("media-col") {
            let member = |n: &str| c.iter().find(|(k, _)| k.as_str() == n).map(|(_, v)| v);
            if let Some(IppValue::Collection(d)) = member("media-size") {
                let side = |n: &str| match d.iter().find(|(k, _)| k.as_str() == n) {
                    Some((_, IppValue::Integer(v))) if *v > 0 => Some(*v as u32 * 10),
                    _ => None,
                };
                size = side("x-dimension").zip(side("y-dimension")).or(size);
            } else if let Some(n) = member("media-size-name").and_then(word) {
                size = media_size(n).or(size);
            }
            for (n, id, words, before) in [
                ("media-source", f::TRAY, &self.trays, &untouched.tray),
                ("media-type", f::MEDIA_TYPE, &self.types, &untouched.media_type),
            ] {
                if let Some(v) = member(n).and_then(word)
                    && before.as_deref() != Some(v)
                    && let Some((_, o)) = words.iter().find(|(k, _)| k == v)
                {
                    s.features.insert(id.into(), o.clone());
                }
            }
        }
        if let Some((w, h)) = size
            && !(near(w, untouched.w_um) && near(h, untouched.h_um))
        {
            // The exact size as the driver knows it, if it does.
            let (w, h) = self.media.iter().find(|m| near(m.1, w) && near(m.2, h)).map_or((whole(w), whole(h)), |m| (m.1, m.2));
            s.media = Some(MediaSize { w_um: w, h_um: h, name: None });
        }
        if pdf {
            // Raster pages are laid out already; for others we do it.
            match get("orientation-requested") {
                Some(IppValue::Enum(3)) => s.orientation = Some(Orientation::Portrait),
                Some(IppValue::Enum(4 | 5)) => s.orientation = Some(Orientation::Landscape),
                _ => {}
            }
            s.scaling = match get("print-scaling").and_then(word) {
                Some("fill") => Scaling::Fill,
                Some("fit") => Scaling::Fit,
                Some("none") => Scaling::Actual,
                _ => Scaling::Auto,
            };
        }
        if let Some(v) = get("page-ranges") {
            let one = |v: &IppValue| match v {
                IppValue::RangeOfInteger { min, max } => Some(format!("{min}-{max}")),
                _ => None,
            };
            s.pages = match v {
                IppValue::Array(l) => l.iter().filter_map(one).collect::<Vec<_>>().join(","),
                v => one(v).unwrap_or_default(),
            };
        }
        s
    }
}

pub fn word(v: &IppValue) -> Option<&str> {
    match v {
        IppValue::Keyword(k) => Some(k.as_str()),
        IppValue::NameWithoutLanguage(n) => Some(n.as_str()),
        IppValue::MimeMediaType(n) => Some(n.as_str()),
        IppValue::Uri(n) => Some(n.as_str()),
        IppValue::Array(l) => l.first().and_then(word),
        _ => None,
    }
}

/// CUPS cuts sizes down to whole points: 80 mm arrive as 79.72. Undoes that.
fn whole(um: u32) -> u32 {
    let up = um.div_ceil(1_000) * 1_000;
    if up - um < 353 { up } else { um }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> Caps {
        let feature = |id: &str, options: &[(&str, &str)], default: &str| Feature {
            id: id.into(),
            name: id.into(),
            group: Default::default(),
            options: options.iter().map(|o| Choice::new(o.0, o.1)).collect(),
            default: Some(default.into()),
            ..Default::default()
        };
        Caps {
            features: vec![
                feature(f::COLOR, &[("color", "Colour"), ("mono", "Black and white")], "mono"),
                feature(f::DUPLEX, &[(f::ONE_SIDED, ""), (f::LONG_EDGE, "")], f::LONG_EDGE),
                feature(f::TRAY, &[("7", "Auto select"), ("1", "Tray 1"), ("2", "Tray 1"), ("3", "紙")], "1"),
            ],
            media: vec![
                Media { id: "9".into(), name: "A4".into(), w_um: 210_000, h_um: 297_000, blocked: false },
                Media { id: "300".into(), name: "Label 62 x 29".into(), w_um: 62_000, h_um: 29_000, blocked: false },
            ],
            default_media: Some(MediaSize { w_um: 210_000, h_um: 297_000, name: None }),
            custom_media: Some(CustomMedia { min_w_um: 50_000, max_w_um: 216_000, min_h_um: 20_000, max_h_um: 1_000_000 }),
            max_copies: 99,
            ..Default::default()
        }
    }

    fn a(n: &str, v: IppValue) -> IppAttribute {
        IppAttribute::with_name(n, v).unwrap()
    }

    #[test]
    fn what_the_user_did_not_choose_is_left_to_the_host() {
        let o = Offer::new(&caps(), &Settings::default(), &[]);
        // Send every announced default back, as printing systems do.
        let all = o.attributes();
        let back: Vec<_> = all
            .iter()
            .filter_map(|x| Some(a(x.name().as_str().strip_suffix("-default")?, x.value().clone())))
            .collect();
        assert!(back.len() > 10);
        assert_eq!(o.settings(&back, true, &o.defaults()), Settings::default());

        // The host changes its mind; the queue still sends the old values.
        let mut now = caps();
        now.features[0].default = Some("color".into());
        now.default_media = Some(MediaSize { w_um: 62_000, h_um: 29_000, name: None });
        let new = Offer::new(&now, &Settings::default(), &[]);
        assert_ne!(new.defaults(), o.defaults());
        assert_eq!(new.settings(&back, true, &o.defaults()), Settings::default());
    }

    #[test]
    fn choices_come_back_as_the_drivers_own_options() {
        let o = Offer::new(&caps(), &Settings::default(), &[]);
        let size = col([("x-dimension", int(7972)), ("y-dimension", int(19967))]);
        let s = o.settings(
            &[
                a("copies", int(2)),
                a("print-color-mode", kw("color")),
                a("sides", kw("one-sided")),
                a("media-col", col([("media-size", size), ("media-source", kw("tray-1-3"))])),
                a("page-ranges", list([range(1, 2), range(5, 5)])),
            ],
            true,
            &o.defaults(),
        );
        assert_eq!(s.copies, Some(2));
        assert_eq!(s.media.map(|m| (m.w_um, m.h_um)), Some((80_000, 200_000)));
        assert_eq!(s.pages, "1-2,5-5");
        assert_eq!(s.features[f::COLOR], "color");
        assert_eq!(s.features[f::DUPLEX], f::ONE_SIDED);
        assert_eq!(s.features[f::TRAY], "2");
    }

    #[test]
    fn paper_names() {
        assert_eq!(media_name("A4", 210_000, 297_000), "iso_a4_210x297mm");
        let n = media_name("Label 62 x 29", 62_000, 29_000);
        assert_eq!(n, "custom_label-62-x-29_62x29mm");
        assert_eq!(media_size(&n), Some((62_000, 29_000)));
        assert_eq!(media_size("na_letter_8.5x11in"), Some((215_900, 279_400)));
        assert_eq!(media_size("nonsense"), None);
    }
}
