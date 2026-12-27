//! Driver-specific settings through the Windows Print Schema.
//!
//! PrintCapabilities lists everything a driver offers, including features
//! that only this driver has. A small PrintTicket with the user's changes is
//! merged into the host's own settings by the driver itself.

use jambatan_core::{CUSTOM, Choice, Feature, FeatureGroup, ValueKind, typed_value};
use roxmltree::{Document, Node};
use std::collections::BTreeMap;
use std::fmt::Write;

const PSF: &str = "http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework";
const PSK: &str = "http://schemas.microsoft.com/windows/2003/08/printing/printschemakeywords";
const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
const XSD: &str = "http://www.w3.org/2001/XMLSchema";

/// Already handled through DEVMODE, or meaningless for a finished document.
const HANDLED: &[&str] = &[
    "PageMediaSize",
    "PageOrientation",
    "PageOutputColor",
    "PageResolution",
    "PageMediaType",
    "PageInputBin",
    "DocumentInputBin",
    "JobInputBin",
    "JobDuplexAllDocumentsContiguously",
    "DocumentDuplex",
    "DocumentCollate",
    "JobDeviceLanguage",
    "PageICMRenderingIntent",
    "PageColorManagement",
];

/// A name with its namespace spelled out, because prefixes differ between
/// documents: `psk:Name` or `{uri}Name`.
fn expand(node: Node, qname: &str) -> String {
    let (prefix, local) = match qname.split_once(':') {
        Some((p, l)) => (Some(p), l),
        None => (None, qname),
    };
    match node.lookup_namespace_uri(prefix) {
        Some(PSK) => format!("psk:{local}"),
        Some(uri) => format!("{{{uri}}}{local}"),
        None => local.to_string(),
    }
}

fn is(node: &Node, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name && node.tag_name().namespace() == Some(PSF)
}

fn children<'a, 'd: 'a>(node: Node<'a, 'd>, name: &'static str) -> impl Iterator<Item = Node<'a, 'd>> {
    node.children().filter(move |n| is(n, name))
}

fn property(node: Node, name: &str) -> Option<String> {
    children(node, "Property")
        .find(|p| p.attribute("name").is_some_and(|n| local(n) == local(name)))
        .and_then(|p| children(p, "Value").next())
        .and_then(|v| v.text())
        .map(|t| t.trim().to_string())
}

/// A scored property holds a value or points to a parameter that the user
/// types.
enum Scored<'a, 'd> {
    Value(Node<'a, 'd>),
    Param(String),
}

fn scored<'a, 'd>(option: Node<'a, 'd>) -> Option<Vec<(String, Scored<'a, 'd>)>> {
    children(option, "ScoredProperty")
        .map(|p| {
            let name = expand(p, p.attribute("name")?);
            if let Some(r) = children(p, "ParameterRef").next() {
                return Some((name, Scored::Param(expand(r, r.attribute("name")?))));
            }
            Some((name, Scored::Value(children(p, "Value").next()?)))
        })
        .collect()
}

fn local(name: &str) -> &str {
    name.rsplit(['}', ':']).next().unwrap_or(name)
}

fn option_id(option: Node) -> Option<String> {
    let props = scored(option)?;
    let mut id = option.attribute("name").map(|n| expand(option, n)).unwrap_or_default();
    if id.is_empty() {
        if props.is_empty() {
            return None;
        }
        for (n, v) in &props {
            let _ = match v {
                Scored::Value(v) => write!(id, "[{}={}]", local(n), v.text().unwrap_or_default().trim()),
                Scored::Param(p) => write!(id, "[{}=${}]", local(n), local(p)),
            };
        }
    }
    Some(id)
}

fn group(name: &str) -> FeatureGroup {
    let n = local(name).to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| n.contains(w));
    if has(&["color", "colour", "ink", "tone", "bright", "contrast", "satur", "icc", "icm", "gamma", "vivid"]) {
        FeatureGroup::Color
    } else if has(&["staple", "punch", "fold", "bind", "cut", "outputbin", "finish"]) {
        FeatureGroup::Finishing
    } else if has(&["quality", "resol", "econo", "draft", "density", "photo"]) {
        FeatureGroup::Quality
    } else if has(&["nup", "border", "scal", "mirror", "negative", "rotat", "booklet", "watermark"]) {
        FeatureGroup::Layout
    } else if has(&["media", "paper"]) {
        FeatureGroup::Paper
    } else {
        FeatureGroup::Other
    }
}

/// Whether an option can be chosen now, and whether it ever can without
/// changing the printer itself: (blocked, never).
fn constrained(option: Node) -> (bool, bool) {
    let c = option.attribute("constrained").map(local).unwrap_or("None");
    (c != "None", c.starts_with("Admin") || c == "DeviceSettings")
}

/// Typed parameters are listed as features with this in front of the name.
const PARAM: &str = "=";

fn parameter_kind(def: Node) -> Option<(ValueKind, String)> {
    let get = |n: &str| property(def, n);
    let num = |n: &str| get(n).and_then(|v| v.parse::<f64>().ok());
    let ty = property_qname(def, "DataType").map_or_else(|| "string".into(), |t| local(&t).to_string());
    let kind = match ty.as_str() {
        "integer" | "int" | "decimal" | "double" | "float" => ValueKind::Number {
            min: num("psk:MinValue")?,
            max: num("psk:MaxValue")?,
            whole: ty.starts_with("int"),
            unit: get("psk:UnitType").unwrap_or_default(),
        },
        "string" => ValueKind::Text {
            min: num("psk:MinLength").unwrap_or(0.0) as u32,
            max: num("psk:MaxLength").unwrap_or(255.0) as u32,
            digits: false,
            secret: false,
        },
        _ => return None,
    };
    Some((kind, ty))
}

/// An option of a feature that DEVMODE handles, which the driver does not
/// allow now.
pub struct Refused {
    /// `psk:` name of the feature.
    pub feature: String,
    pub option: String,
    pub name: String,
    pub never: bool,
}

pub fn refused(capabilities: &str) -> anyhow::Result<Vec<Refused>> {
    let doc = Document::parse(capabilities)?;
    let mut out = Vec::new();
    for f in children(doc.root_element(), "Feature") {
        let Some(feature) = f.attribute("name").map(|n| expand(f, n)) else { continue };
        for o in children(f, "Option") {
            let (blocked, never) = constrained(o);
            if let (true, Some(option)) = (blocked, option_id(o)) {
                let name = property(o, "psk:DisplayName").unwrap_or_default();
                out.push(Refused { feature: feature.clone(), option, name, never });
            }
        }
    }
    Ok(out)
}

/// Features that DEVMODE does not cover, with the host's current choice.
pub fn vendor_features(capabilities: &str, ticket: &str) -> anyhow::Result<Vec<Feature>> {
    let doc = Document::parse(capabilities)?;
    let current = selected(ticket).unwrap_or_default();
    let mut out: Vec<Feature> = Vec::new();
    let mut params: Vec<String> = Vec::new();
    for f in children(doc.root_element(), "Feature") {
        let Some(name) = f.attribute("name").map(|n| expand(f, n)) else { continue };
        let many = property_qname(f, "SelectionType").is_some_and(|t| t == "psk:PickMany");
        if many || name.strip_prefix("psk:").is_some_and(|n| HANDLED.contains(&n)) {
            continue;
        }
        let mut options: Vec<Choice> = Vec::new();
        for o in children(f, "Option") {
            let Some(id) = option_id(o) else { continue };
            if options.iter().any(|c| c.id == id) {
                continue;
            }
            let (blocked, never) = constrained(o);
            if never && current.get(&name) != Some(&id) {
                continue; // the printer lacks the part for it
            }
            for (_, v) in scored(o).unwrap_or_default() {
                if let Scored::Param(p) = v
                    && !params.contains(&p)
                {
                    params.push(p);
                }
            }
            let shown = property(o, "psk:DisplayName").filter(|n| !n.is_empty());
            options.push(Choice { name: shown.unwrap_or_else(|| local(&id).to_string()), id, blocked });
        }
        if options.len() < 2 {
            continue;
        }
        let shown = property(f, "psk:DisplayName").filter(|n| !n.is_empty());
        out.push(Feature {
            name: shown.unwrap_or_else(|| local(&name).to_string()),
            group: group(&name),
            default: current.get(&name).filter(|c| options.iter().any(|o| o.id == **c)).cloned(),
            id: format!("pt:{name}"),
            options,
            ..Default::default()
        });
    }
    for d in children(doc.root_element(), "ParameterDef") {
        let Some(name) = d.attribute("name").map(|n| expand(d, n)) else { continue };
        // Common ones without a feature are copies and the like.
        if !params.contains(&name) && name.starts_with("psk:") {
            continue;
        }
        let Some((kind, _)) = parameter_kind(d) else { continue };
        // Drivers also keep their whole state in one, which is nothing to type.
        let unusable = matches!(kind, ValueKind::Text { max, .. } if max > 1000) || name.ends_with("DevmodeSnapshot");
        if unusable {
            continue;
        }
        let id = format!("{PARAM}{name}");
        let shown = property(d, "psk:DisplayName").filter(|n| !n.is_empty());
        out.push(Feature {
            name: shown.unwrap_or_else(|| local(&name).to_string()),
            group: group(&name),
            default: current.get(&id).cloned().or_else(|| property(d, "psk:DefaultValue").map(|v| format!("{CUSTOM}{v}"))),
            id: format!("pt:{id}"),
            value: Some(kind),
            ..Default::default()
        });
    }
    Ok(out)
}

fn property_qname(f: Node, name: &str) -> Option<String> {
    let p = children(f, "Property").find(|p| p.attribute("name").is_some_and(|n| local(n) == name))?;
    let v = children(p, "Value").next()?;
    Some(expand(v, v.text()?.trim()))
}

/// What a PrintTicket has chosen: feature name → option id.
pub fn selected(ticket: &str) -> anyhow::Result<BTreeMap<String, String>> {
    let doc = Document::parse(ticket)?;
    Ok(children(doc.root_element(), "Feature")
        .filter_map(|f| {
            let name = expand(f, f.attribute("name")?);
            let id = option_id(children(f, "Option").next()?)?;
            Some((name, id))
        })
        .chain(children(doc.root_element(), "ParameterInit").filter_map(|p| {
            let name = expand(p, p.attribute("name")?);
            let v = children(p, "Value").next()?.text().unwrap_or_default().trim();
            Some((format!("{PARAM}{name}"), format!("{CUSTOM}{v}")))
        }))
        .collect())
}

/// A ticket holding only the wanted changes. Returns it with the ids the
/// driver does not offer.
pub fn delta(capabilities: &str, wanted: &[(&str, &str)]) -> anyhow::Result<(String, Vec<String>)> {
    let doc = Document::parse(capabilities)?;
    let mut names = Names::default();
    let mut body = String::new();
    let mut unknown = Vec::new();
    for (feature, option) in wanted {
        let name = feature.strip_prefix("pt:").unwrap_or(feature);
        if let Some(param) = name.strip_prefix(PARAM) {
            let def = children(doc.root_element(), "ParameterDef")
                .find(|d| d.attribute("name").is_some_and(|n| expand(*d, n) == param))
                .and_then(parameter_kind);
            match (def, typed_value(option)) {
                (Some((kind, ty)), Some(v)) if kind.accepts(v) => write!(
                    body,
                    "<psf:ParameterInit name=\"{}\"><psf:Value xsi:type=\"xsd:{ty}\">{}</psf:Value></psf:ParameterInit>",
                    names.qname(param),
                    escape(v)
                )?,
                _ => unknown.push(format!("{feature}={option}")),
            }
            continue;
        }
        let found = children(doc.root_element(), "Feature")
            .find(|f| f.attribute("name").is_some_and(|n| expand(*f, n) == name))
            .and_then(|f| children(f, "Option").find(|o| option_id(*o).as_deref() == Some(option)));
        let Some(o) = found else {
            unknown.push(format!("{feature}={option}"));
            continue;
        };
        write!(body, "<psf:Feature name=\"{}\"><psf:Option", names.qname(name))?;
        if let Some(n) = o.attribute("name") {
            write!(body, " name=\"{}\"", names.qname(&expand(o, n)))?;
        }
        body.push('>');
        for (p, v) in scored(o).unwrap_or_default() {
            let v = match v {
                Scored::Value(v) => v,
                Scored::Param(r) => {
                    let (p, r) = (names.qname(&p), names.qname(&r));
                    write!(body, "<psf:ScoredProperty name=\"{p}\"><psf:ParameterRef name=\"{r}\"/></psf:ScoredProperty>")?;
                    continue;
                }
            };
            let ty = v.attribute((XSI, "type")).map_or("string", local).to_string();
            let text = v.text().unwrap_or_default().trim();
            let text = if ty == "QName" { names.qname(&expand(v, text)) } else { escape(text) };
            write!(
                body,
                "<psf:ScoredProperty name=\"{}\"><psf:Value xsi:type=\"xsd:{}\">{text}</psf:Value></psf:ScoredProperty>",
                names.qname(&p),
                escape(&ty)
            )?;
        }
        body.push_str("</psf:Option></psf:Feature>");
    }
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><psf:PrintTicket xmlns:psf=\"{PSF}\" xmlns:psk=\"{PSK}\" xmlns:xsi=\"{XSI}\" xmlns:xsd=\"{XSD}\""
    );
    for (i, uri) in names.0.iter().enumerate() {
        write!(xml, " xmlns:v{i}=\"{}\"", escape(uri))?;
    }
    write!(xml, " version=\"1\">{body}</psf:PrintTicket>")?;
    Ok((xml, unknown))
}

/// A ticket that asks for a paper of any size, in micrometres. Returns what
/// the driver lacks for it as well.
pub fn custom_media(capabilities: &str, w_um: u32, h_um: u32) -> anyhow::Result<(String, Vec<String>)> {
    let size = |v: u32| format!("{CUSTOM}{v}");
    delta(
        capabilities,
        &[
            ("pt:psk:PageMediaSize", "psk:CustomMediaSize"),
            ("pt:=psk:PageMediaSizeMediaSizeWidth", &size(w_um)),
            ("pt:=psk:PageMediaSizeMediaSizeHeight", &size(h_um)),
        ],
    )
}

#[derive(Default)]
struct Names(Vec<String>);

impl Names {
    fn qname(&mut self, expanded: &str) -> String {
        let Some((uri, local)) = expanded.strip_prefix('{').and_then(|r| r.split_once('}')) else {
            return escape(expanded);
        };
        let i = self.0.iter().position(|u| u == uri).unwrap_or_else(|| {
            self.0.push(uri.to_string());
            self.0.len() - 1
        });
        format!("v{i}:{}", escape(local))
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: &str = r#"<?xml version="1.0"?>
<psf:PrintCapabilities xmlns:psf="http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema" version="1" xmlns:ns0="urn:acme:driver" xmlns:psk="http://schemas.microsoft.com/windows/2003/08/printing/printschemakeywords">
<psf:Feature name="psk:PageMediaSize"><psf:Option name="psk:ISOA4"/><psf:Option name="psk:ISOA5"/></psf:Feature>
<psf:Feature name="ns0:ColorTone">
 <psf:Property name="psk:DisplayName"><psf:Value xsi:type="xsd:string">Colour tone</psf:Value></psf:Property>
 <psf:Option name="ns0:Natural"><psf:Property name="psk:DisplayName"><psf:Value xsi:type="xsd:string">Natural</psf:Value></psf:Property></psf:Option>
 <psf:Option name="ns0:Vivid"><psf:Property name="psk:DisplayName"><psf:Value xsi:type="xsd:string">Vivid &amp; bright</psf:Value></psf:Property></psf:Option>
</psf:Feature>
<psf:Feature name="psk:JobNUpAllDocumentsContiguously">
 <psf:Option><psf:ScoredProperty name="psk:PagesPerSheet"><psf:Value xsi:type="xsd:integer">1</psf:Value></psf:ScoredProperty></psf:Option>
 <psf:Option><psf:ScoredProperty name="psk:PagesPerSheet"><psf:Value xsi:type="xsd:integer">2</psf:Value></psf:ScoredProperty></psf:Option>
 <psf:Option constrained="psk:PrintTicketSettings"><psf:ScoredProperty name="psk:PagesPerSheet"><psf:Value xsi:type="xsd:integer">4</psf:Value></psf:ScoredProperty></psf:Option>
</psf:Feature>
<psf:Feature name="ns0:Darkness">
 <psf:Option name="ns0:Printer"/>
 <psf:Option name="ns0:Set"><psf:ScoredProperty name="ns0:Level"><psf:ParameterRef name="ns0:DarknessLevel"/></psf:ScoredProperty></psf:Option>
</psf:Feature>
<psf:Feature name="psk:JobStapleAllDocuments">
 <psf:Option name="psk:None" constrained="psk:None"/><psf:Option name="psk:StapleTopLeft" constrained="psk:DeviceSettings"/>
</psf:Feature>
<psf:ParameterDef name="ns0:DarknessLevel">
 <psf:Property name="psf:DataType"><psf:Value xsi:type="xsd:QName">xsd:integer</psf:Value></psf:Property>
 <psf:Property name="psk:DisplayName"><psf:Value xsi:type="xsd:string">Darkness</psf:Value></psf:Property>
 <psf:Property name="psf:DefaultValue"><psf:Value xsi:type="xsd:integer">15</psf:Value></psf:Property>
 <psf:Property name="psf:MinValue"><psf:Value xsi:type="xsd:integer">0</psf:Value></psf:Property>
 <psf:Property name="psf:MaxValue"><psf:Value xsi:type="xsd:integer">30</psf:Value></psf:Property>
</psf:ParameterDef>
<psf:ParameterDef name="psk:JobCopiesAllDocuments">
 <psf:Property name="psf:DataType"><psf:Value xsi:type="xsd:QName">xsd:integer</psf:Value></psf:Property>
 <psf:Property name="psf:MinValue"><psf:Value xsi:type="xsd:integer">1</psf:Value></psf:Property>
 <psf:Property name="psf:MaxValue"><psf:Value xsi:type="xsd:integer">99</psf:Value></psf:Property>
</psf:ParameterDef>
</psf:PrintCapabilities>"#;

    const TICKET: &str = r#"<psf:PrintTicket xmlns:psf="http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework" xmlns:x="urn:acme:driver" version="1"><psf:Feature name="x:ColorTone"><psf:Option name="x:Vivid"/></psf:Feature></psf:PrintTicket>"#;

    #[test]
    fn driver_features_are_listed_with_the_host_choice() {
        let f = vendor_features(CAPS, TICKET).unwrap();
        assert_eq!(f.len(), 4, "{f:#?}");
        assert_eq!(f[0].name, "Colour tone");
        assert_eq!(f[0].group, FeatureGroup::Color);
        assert_eq!(f[0].options[1].name, "Vivid & bright");
        assert_eq!(f[0].default.as_deref(), Some("{urn:acme:driver}Vivid"));
        assert_eq!(f[1].options.len(), 3);
        assert!(!f[1].options[1].blocked && f[1].options[2].blocked);
        assert_eq!(f[2].options[1].id, "{urn:acme:driver}Set");
        assert_eq!((f[3].name.as_str(), f[3].default.as_deref()), ("Darkness", Some("Custom.15")));
        assert_eq!(f[3].value, Some(ValueKind::Number { min: 0.0, max: 30.0, whole: true, unit: String::new() }));
        let r = refused(CAPS).unwrap();
        assert_eq!((r.len(), r[1].never), (2, true));
        assert_eq!(f[1].options[1].id, "[PagesPerSheet=2]");
    }

    #[test]
    fn a_paper_of_any_size_is_asked_for_in_the_drivers_own_terms() {
        assert_eq!(custom_media(CAPS, 80_000, 200_000).unwrap().1.len(), 3);
        let size = |n: &str| {
            format!(
                r#"<psf:ParameterDef name="psk:PageMediaSizeMediaSize{n}">
<psf:Property name="psf:DataType"><psf:Value xsi:type="xsd:QName">xsd:integer</psf:Value></psf:Property>
<psf:Property name="psf:MinValue"><psf:Value xsi:type="xsd:integer">50800</psf:Value></psf:Property>
<psf:Property name="psf:MaxValue"><psf:Value xsi:type="xsd:integer">900000</psf:Value></psf:Property></psf:ParameterDef>"#
            )
        };
        let option = r#"<psf:Option name="psk:CustomMediaSize">
<psf:ScoredProperty name="psk:MediaSizeWidth"><psf:ParameterRef name="psk:PageMediaSizeMediaSizeWidth"/></psf:ScoredProperty>
<psf:ScoredProperty name="psk:MediaSizeHeight"><psf:ParameterRef name="psk:PageMediaSizeMediaSizeHeight"/></psf:ScoredProperty></psf:Option></psf:Feature>"#;
        let caps = CAPS.replacen("</psf:Feature>", option, 1).replace("</psf:PrintCapabilities>", &(size("Width") + &size("Height") + "</psf:PrintCapabilities>"));
        let (xml, unknown) = custom_media(&caps, 80_000, 200_000).unwrap();
        assert!(unknown.is_empty(), "{unknown:?}");
        let s = selected(&xml).unwrap();
        assert_eq!(s["psk:PageMediaSize"], "psk:CustomMediaSize");
        assert_eq!(s["=psk:PageMediaSizeMediaSizeHeight"], "Custom.200000");
        assert_eq!(custom_media(&caps, 20_000, 200_000).unwrap().1.len(), 1);
    }

    #[test]
    fn changes_survive_the_round_trip_through_a_ticket() {
        let want = [
            ("pt:{urn:acme:driver}ColorTone", "{urn:acme:driver}Natural"),
            ("pt:psk:JobNUpAllDocumentsContiguously", "[PagesPerSheet=2]"),
            ("pt:{urn:acme:driver}Darkness", "{urn:acme:driver}Set"),
            ("pt:={urn:acme:driver}DarknessLevel", "Custom.22"),
            ("pt:={urn:acme:driver}DarknessLevel", "Custom.31"),
            ("pt:psk:Nope", "x"),
        ];
        let (xml, unknown) = delta(CAPS, &want).unwrap();
        assert_eq!(unknown, ["pt:={urn:acme:driver}DarknessLevel=Custom.31", "pt:psk:Nope=x"]);
        let s = selected(&xml).unwrap();
        assert_eq!(s["{urn:acme:driver}ColorTone"], "{urn:acme:driver}Natural");
        assert_eq!(s["{urn:acme:driver}Darkness"], "{urn:acme:driver}Set");
        assert_eq!(s["={urn:acme:driver}DarknessLevel"], "Custom.22");
        assert!(xml.contains("ParameterRef name=\"v0:DarknessLevel\""));
        assert_eq!(s["psk:JobNUpAllDocumentsContiguously"], "[PagesPerSheet=2]");
    }
}
