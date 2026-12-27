//! Linux and macOS: hands documents to CUPS, which already knows the driver.

use crate::ppd::Ppd;
use crate::render::Document;
use crate::{Backend, PrintOutcome, PrintRequest, SpoolState};
use anyhow::{Context, Result, bail, ensure};
use jambatan_core::*;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::Command;
use std::time::Duration;

#[derive(Default)]
pub struct CupsBackend {}

/// Runs a CUPS command in English, whatever the system language is.
fn run(cmd: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(cmd)
        .args(args)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .output()
        .with_context(|| format!("`{cmd}` is not installed; CUPS is needed to print"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("{}", err.trim().trim_start_matches(&format!("{cmd}: ")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `lp -o` splits its text at blanks, so a typed value must not hold any.
fn quoted(v: &str) -> String {
    let mut out = String::new();
    for c in v.chars() {
        if !c.is_alphanumeric() && !"._-+".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn fetch_ppd(printer: &str) -> Result<String> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 631));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let path: String = printer
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    write!(s, "GET /printers/{path}.ppd HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
    let mut raw = Vec::new();
    s.take(8 * 1024 * 1024).read_to_end(&mut raw)?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").context("bad answer from CUPS")?;
    ensure!(head.split_whitespace().nth(1) == Some("200"), "this queue has no driver file");
    Ok(body.to_string())
}

fn ppd(printer: &str) -> Result<Ppd> {
    match fetch_ppd(printer) {
        Ok(t) => Ok(Ppd::parse(&t)),
        Err(e) => {
            tracing::debug!(printer, "no PPD: {e:#}");
            // Raw queues have no options, and that is a valid answer.
            Ok(Ppd::default())
        }
    }
}

impl CupsBackend {
    fn check_name(name: &str) -> Result<()> {
        ensure!(!name.is_empty() && !name.starts_with('-') && !name.contains(['/', '\0']), "invalid printer name");
        Ok(())
    }
}

impl Backend for CupsBackend {
    fn list(&self) -> Result<Vec<PrinterInfo>> {
        let devices = match run("lpstat", &["-v"]) {
            Ok(t) => t,
            Err(e) if e.to_string().contains("No destinations") => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        let default = run("lpstat", &["-d"]).unwrap_or_default();
        let default = default.split_once(": ").map(|(_, n)| n.trim().to_string());
        let mut out: Vec<PrinterInfo> = devices
            .lines()
            .filter_map(|l| l.strip_prefix("device for ")?.split_once(": "))
            .map(|(name, uri)| PrinterInfo {
                id: crate::printer_id(name),
                name: name.into(),
                model: String::new(),
                port: uri.into(),
                // A printer that we added here ourselves must not be shared
                // again.
                connection: if uri.contains("//127.0.0.1:476") { "local" } else { uri.split(':').next().unwrap_or_default() }.into(),
                location: String::new(),
                is_default: default.as_deref() == Some(name),
                state: PrinterState::Unknown,
            })
            .collect();
        parse_states(&run("lpstat", &["-l", "-p"]).unwrap_or_default(), &mut out);
        Ok(out)
    }

    fn caps(&self, printer: &str) -> Result<Caps> {
        Self::check_name(printer)?;
        Ok(ppd(printer)?.caps())
    }

    fn caps_with(&self, printer: &str, settings: &Settings, _preset: Option<&[u8]>) -> Result<Caps> {
        Self::check_name(printer)?;
        Ok(ppd(printer)?.caps_with(settings))
    }

    fn print(&self, req: &PrintRequest<'_>) -> Result<PrintOutcome> {
        Self::check_name(req.printer)?;
        req.check_cancelled()?;
        let mut args: Vec<String> = vec!["-d".into(), req.printer.into(), "-t".into()];
        let title: String = req.doc_name.chars().filter(|c| !c.is_control()).take(120).collect();
        args.push(if title.is_empty() { "Jambatan".into() } else { title });
        let mut opt = |v: String| args.extend(["-o".to_string(), v]);
        let mut warnings = Vec::new();
        let s = req.settings;
        if req.format == DocFormat::Raw {
            opt("raw".into());
        } else {
            let ppd = ppd(req.printer)?;
            let caps = ppd.caps();
            let (options, refused) = ppd.to_options(&s.features);
            warnings = refused;
            warnings.extend(ppd.conflicts(s));
            for (k, v) in options {
                opt(format!("{k}={}", quoted(&v)));
            }
            let media = if s.media_from_document {
                let d = Document::open(req.document, req.format)?;
                let sizes: Vec<_> = (0..d.page_count()).map(|i| d.page_size(i)).collect();
                let (w, h) = sizes[0];
                if sizes.iter().any(|p| (p.0 - w).abs() > 1_000.0 || (p.1 - h).abs() > 1_000.0) {
                    warnings.push("pages have different sizes; the size of the first page was used".into());
                }
                Some(MediaSize { w_um: w as u32, h_um: h as u32, name: None })
            } else {
                s.media.clone()
            };
            if let Some(m) = media {
                if let Some(p) = caps.find_media(&m) {
                    opt(format!("PageSize={}", p.id));
                } else if let Some(problem) = caps.media_problem(&m) {
                    bail!(problem);
                } else if let Some((w, h)) = caps.custom_media.and_then(|c| c.fit(m.w_um, m.h_um)) {
                    opt(format!("PageSize=Custom.{}x{}mm", w as f64 / 1000.0, h as f64 / 1000.0));
                }
            }
            match s.orientation {
                Some(Orientation::Landscape) => opt("orientation-requested=4".into()),
                Some(Orientation::Portrait) => opt("orientation-requested=3".into()),
                None => {}
            }
            opt(format!(
                "print-scaling={}",
                match s.scaling {
                    Scaling::Auto => "auto",
                    Scaling::Actual => "none",
                    Scaling::Fit => "fit",
                    Scaling::Fill => "fill",
                }
            ));
            if !s.pages.is_empty() {
                // Checked here because CUPS reads a bad range as "everything".
                parse_pages(&s.pages, usize::MAX >> 1)?;
                opt(format!("page-ranges={}", s.pages.replace(' ', "")));
            }
            if s.copies.unwrap_or(1) > 1 {
                opt(format!("copies={}", s.copies.unwrap_or(1)));
                let collate = s.features.get(std_feature::COLLATE).is_none_or(|c| c == "on");
                opt(format!("collate={collate}"));
            }
        }
        args.push("--".into());
        args.push(req.document.to_str().context("unusable file name")?.into());
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let said = run("lp", &refs)?;
        // "request id is Name-42 (1 file(s))"
        let spool_id = said
            .split_whitespace()
            .find_map(|w| w.strip_prefix(req.printer)?.strip_prefix('-')?.parse().ok());
        Ok(PrintOutcome { spool_id, warnings })
    }

    fn spool_state(&self, printer: &str, spool_id: u32) -> Result<SpoolState> {
        Self::check_name(printer)?;
        let list = run("lpstat", &["-l", "-W", "not-completed", "-o", printer])?;
        let job = format!("{printer}-{spool_id}");
        let mut lines = list.lines().skip_while(|l| l.split_whitespace().next() != Some(&job));
        if lines.next().is_none() {
            return Ok(SpoolState::Finished);
        }
        let status = lines
            .take_while(|l| l.starts_with(char::is_whitespace))
            .find_map(|l| l.trim().strip_prefix("Status:"))
            .unwrap_or_default();
        Ok(SpoolState::Active(status.trim().into()))
    }

    fn cancel(&self, printer: &str, spool_id: u32) -> Result<()> {
        Self::check_name(printer)?;
        run("cancel", &[&format!("{printer}-{spool_id}")]).map(drop)
    }
}

/// Reads `lpstat -l -p`.
fn parse_states(text: &str, printers: &mut [PrinterInfo]) {
    let mut current: Option<usize> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("printer ") {
            let name = rest.split_whitespace().next().unwrap_or_default();
            current = printers.iter().position(|p| p.name == name);
            if let Some(i) = current {
                printers[i].state = if rest.contains(" disabled ") {
                    PrinterState::Paused
                } else if rest.contains("now printing") {
                    PrinterState::Printing
                } else {
                    PrinterState::Ready
                };
            }
        } else if let Some(p) = current.map(|i| &mut printers[i])
            && let Some((k, v)) = line.trim().split_once(':')
        {
            let v = v.trim();
            match k {
                "Description" => p.model = v.into(),
                "Location" => p.location = v.into(),
                "Alerts" => {
                    let v = v.to_lowercase();
                    if v.contains("offline") {
                        p.state = PrinterState::Offline;
                    } else if v.contains("jam") {
                        p.state = PrinterState::PaperJam;
                    } else if v.contains("media-empty") || v.contains("media-needed") {
                        p.state = PrinterState::PaperOut;
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_are_read_from_lpstat() {
        let mut p = vec![
            PrinterInfo { name: "PDF".into(), ..Default::default() },
            PrinterInfo { name: "Laser".into(), ..Default::default() },
        ];
        parse_states(
            "printer PDF is idle.  enabled since Sat 01 Jan 2028\n\tForm mounted:\n\tDescription: My PDF\n\tAlerts: none\n\tLocation: Shop\nprinter Laser now printing Laser-3.  enabled since x\n\tAlerts: offline-report\n",
            &mut p,
        );
        assert_eq!(p[0].state, PrinterState::Ready);
        assert_eq!((p[0].model.as_str(), p[0].location.as_str()), ("My PDF", "Shop"));
        assert_eq!(p[1].state, PrinterState::Offline);
    }

    #[test]
    fn hostile_printer_names_are_refused() {
        for n in ["", "-o", "../x"] {
            assert!(CupsBackend::check_name(n).is_err());
        }
    }
}
