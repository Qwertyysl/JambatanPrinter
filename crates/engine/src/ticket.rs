//! Driver-specific settings through the Windows Print Schema.
//!
//! PrintCapabilities lists everything a driver offers, including features
//! that only this driver has. A small PrintTicket with the user's changes is
//! merged into the host's own settings by the driver itself.

use jambatan_core::{Choice, Feature, FeatureGroup};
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
        .find(|p| p.attribute("name").is_some_and(|n| expand(*p, n) == name))
        .and_then(|p| children(p, "Value").next())
        .and_then(|v| v.text())
        .map(|t| t.trim().to_string())
}

/// Scored properties with a fixed value. `None` if one needs a parameter
/// that the user would have to type.
fn scored<'a, 'd>(option: Node<'a, 'd>) -> Option<Vec<(String, Node<'a, 'd>)>> {
    children(option, "ScoredProperty")
        .map(|p| {
            let v = children(p, "Value").next()?;
            Some((expand(p, p.attribute("name")?), v))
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
            let _ = write!(id, "[{}={}]", local(n), v.text().unwrap_or_default().trim());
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

/// Features that DEVMODE does not cover, with the host's current choice.
pub fn vendor_features(capabilities: &str, ticket: &str) -> anyhow::Result<Vec<Feature>> {
    let doc = Document::parse(capabilities)?;
    let current = selected(ticket).unwrap_or_default();
    let mut out: Vec<Feature> = Vec::new();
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
            let shown = property(o, "psk:DisplayName").filter(|n| !n.is_empty());
            options.push(Choice { name: shown.unwrap_or_else(|| local(&id).to_string()), id });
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
 <psf:Option><psf:ScoredProperty name="psk:PagesPerSheet"><psf:ParameterRef name="psk:X"/></psf:ScoredProperty></psf:Option>
</psf:Feature>
</psf:PrintCapabilities>"#;

    const TICKET: &str = r#"<psf:PrintTicket xmlns:psf="http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework" xmlns:x="urn:acme:driver" version="1"><psf:Feature name="x:ColorTone"><psf:Option name="x:Vivid"/></psf:Feature></psf:PrintTicket>"#;

    #[test]
    fn driver_features_are_listed_with_the_host_choice() {
        let f = vendor_features(CAPS, TICKET).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].name, "Colour tone");
        assert_eq!(f[0].group, FeatureGroup::Color);
        assert_eq!(f[0].options[1].name, "Vivid & bright");
        assert_eq!(f[0].default.as_deref(), Some("{urn:acme:driver}Vivid"));
        assert_eq!(f[1].options.len(), 2);
        assert_eq!(f[1].options[1].id, "[PagesPerSheet=2]");
    }

    #[test]
    fn changes_survive_the_round_trip_through_a_ticket() {
        let want = [
            ("pt:{urn:acme:driver}ColorTone", "{urn:acme:driver}Natural"),
            ("pt:psk:JobNUpAllDocumentsContiguously", "[PagesPerSheet=2]"),
            ("pt:psk:Nope", "x"),
        ];
        let (xml, unknown) = delta(CAPS, &want).unwrap();
        assert_eq!(unknown, ["pt:psk:Nope=x"]);
        let s = selected(&xml).unwrap();
        assert_eq!(s["{urn:acme:driver}ColorTone"], "{urn:acme:driver}Natural");
        assert_eq!(s["psk:JobNUpAllDocumentsContiguously"], "[PagesPerSheet=2]");
    }
}
