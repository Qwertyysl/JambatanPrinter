//! Reads every printer description in a folder and checks that nothing the
//! driver offers is lost: `ppd_survey <folder>`.
//!
//! Drivers for this check come with Linux distributions: openprinting-ppds,
//! foomatic-db-compressed-ppds, printer-driver-escpr, … They are not part of
//! this repository.

#[cfg(unix)]
fn main() {
    use jambatan_core::{Settings, std_feature as f};
    use jambatan_engine::ppd::Ppd;
    use std::collections::{BTreeMap, HashMap, HashSet};

    let mut files = Vec::new();
    let mut dirs = vec![std::path::PathBuf::from(std::env::args().nth(1).expect("a folder"))];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() { dirs.push(e.path()) } else { files.push(e.path()) }
        }
    }
    let part = files.len().div_ceil(std::thread::available_parallelism().map_or(4, |n| n.get())).max(1);
    let results: Vec<_> = std::thread::scope(|s| {
        let work: Vec<_> = files.chunks(part).map(|files| s.spawn(move || files.iter().map(|p| check(p)).collect::<Vec<_>>())).collect();
        work.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });

    fn check(path: &std::path::Path) -> Vec<(&'static str, String)> {
        let data = std::fs::read(path).unwrap();
        let text = String::from_utf8_lossy(&data);
        let mut out = Vec::new();
        let ppd = Ppd::parse(&text);
        let caps = ppd.caps();
        // An independent, simple reading of the same file.
        let mut raw: BTreeMap<&str, HashSet<&str>> = BTreeMap::new();
        let mut hardware = HashSet::new();
        let (mut open, mut group) = ("", "");
        for l in text.lines() {
            let word = |s: &'static str| l.strip_prefix(s).map(|r| r.trim_start_matches([' ', '\t', ':', '*', '"']).split(['/', ':', ' ', '"']).next().unwrap_or("").trim());
            if let Some(g) = word("*OpenGroup:") { group = g }
            else if l.starts_with("*CloseGroup") { group = "" }
            else if let Some(k) = word("*OpenUI").or(word("*JCLOpenUI")) {
                open = k;
                raw.entry(k).or_default();
                if group == "InstallableOptions" { hardware.insert(k); }
            } else if l.starts_with("*CloseUI") || l.starts_with("*JCLCloseUI") { open = "" }
            else if !open.is_empty() && let Some(r) = l.strip_prefix('*').and_then(|r| r.strip_prefix(open)).filter(|r| r.starts_with([' ', '\t'])) {
                raw.get_mut(open).unwrap().insert(r.trim().split(['/', ':']).next().unwrap().trim());
            }
        }
        let mut hidden = 0;
        for (k, choices) in &raw {
            if hardware.contains(k) || ["PageRegion", "Collate", "Copies", "JCLCopies"].contains(k) {
                continue;
            }
            if *k == "PageSize" {
                let papers = text.lines().filter(|l| l.starts_with("*PaperDimension")).count().min(choices.len());
                if caps.media.is_empty() && papers > 0 { out.push(("no papers", k.to_string())) }
                continue;
            }
            // Try every choice as a user would and see that it arrives.
            for c in choices {
                let lost = [("ppd:", *k), (f::TRAY, "InputSlot"), (f::MEDIA_TYPE, "MediaType"), (f::RESOLUTION, "Resolution")].iter().all(|(id, native)| {
                    if native != k { return true }
                    let id = if *id == "ppd:" { format!("ppd:{k}") } else { id.to_string() };
                    let o = ppd.to_options(&[(id, c.to_string())].into()).0;
                    o != [(k.to_string(), c.to_string())]
                });
                let plain = lost && caps.features.iter().filter(|x| x.id == f::DUPLEX || x.id == f::COLOR).any(|x| {
                    x.options.iter().any(|o| ppd.to_options(&[(x.id.clone(), o.id.clone())].into()).0 == [(k.to_string(), c.to_string())])
                });
                if lost && !plain && choices.len() > 1 && !lost_feature(&caps, &ppd, k) { out.push(("choice lost", format!("{k}={c}"))) }
            }
            if choices.len() > 1 && lost_feature(&caps, &ppd, k) { hidden += 1 }
        }
        if hidden > 0 { out.push(("hidden: no hardware for it", String::new())) }
        if text.contains("ColorDevice: True") && caps.feature(f::COLOR).is_none() { out.push(("colour printer without a switch", raw.keys().filter(|k| k.contains("olor") || k.contains("ray")).copied().collect::<Vec<_>>().join(","))) }
        if text.contains("*OpenUI *Duplex") && caps.feature(f::DUPLEX).is_none() { out.push(("duplex not offered", String::new())) }
        if caps.features.iter().any(|x| x.value.is_some()) { out.push(("typed values", String::new())) }
        if caps.custom_media.is_some() { out.push(("custom paper", String::new())) }
        if !ppd.conflicts(&Settings::default()).is_empty() { out.push(("own defaults conflict", String::new())) }
        for x in &caps.features {
            if x.default.as_ref().is_some_and(|d| !x.accepts(d)) { out.push(("default is no choice", format!("{}={:?}", x.id, x.default))) }
        }
        out
    }
    fn lost_feature(caps: &jambatan_core::Caps, ppd: &Ppd, k: &str) -> bool {
        !caps.features.iter().any(|x| x.id.strip_prefix("ppd:") == Some(k)
            || x.options.first().is_some_and(|o| ppd.to_options(&[(x.id.clone(), o.id.clone())].into()).0.iter().any(|(a, _)| a == k))
            || (x.options.is_empty() && x.id.ends_with(k)))
    }

    let mut files_with: HashMap<&str, usize> = HashMap::new();
    let mut what: HashMap<&str, HashMap<String, usize>> = HashMap::new();
    for r in &results {
        for k in r.iter().map(|x| x.0).collect::<HashSet<_>>() { *files_with.entry(k).or_default() += 1 }
        for (k, v) in r { *what.entry(k).or_default().entry(v.clone()).or_default() += 1 }
    }
    println!("{} drivers", results.len());
    if let Some(want) = std::env::args().nth(2) {
        for (f, r) in files.iter().zip(&results).filter(|(_, r)| r.iter().any(|x| format!("{x:?}").contains(&want))).take(8) {
            println!("{} {r:?}", f.display());
        }
    }
    for (k, n) in files_with {
        let mut top: Vec<_> = what[k].iter().filter(|(v, _)| !v.is_empty()).collect();
        top.sort_by_key(|x| std::cmp::Reverse(x.1));
        println!("{k}: {n} {:?}", &top[..top.len().min(12)]);
    }
    if what.contains_key("choice lost") || what.contains_key("no papers") { std::process::exit(1) }
}

#[cfg(not(unix))]
fn main() {}
