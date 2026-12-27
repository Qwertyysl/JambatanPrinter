//! A printer made of files. It draws every sheet to a PNG and writes down the
//! settings it received, so that tests can look at the "paper".

use crate::layout::Sheet;
use crate::render::{Document, PageSink, Raster};
use crate::{Backend, PrintOutcome, PrintRequest, SpoolState};
use anyhow::{Result, bail, ensure};
use jambatan_core::std_feature as f;
use jambatan_core::*;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const COLOR_PRINTER: &str = "Virtual Colour Printer";
pub const RECEIPT_PRINTER: &str = "Virtual Receipt Printer";

/// Printers with a broken driver, for a folder with a file `faults` in it.
/// Only for [`crate::isolated`]: each does to its process what it is named
/// after.
pub const HANGING_PRINTER: &str = "Virtual Hanging Printer";
pub const CRASHING_PRINTER: &str = "Virtual Crashing Printer";

pub struct VirtualBackend {
    dir: PathBuf,
    next: AtomicU32,
    /// Milliseconds per sheet, to give tests time to interfere.
    pub page_delay_ms: AtomicU32,
    /// While false every printer reports that it is offline.
    pub online: Mutex<bool>,
    /// What the list of printers does: 0 works, 1 is empty, 2 fails.
    pub trouble: AtomicU32,
    /// It promises to tell about changes, as Windows does.
    pub tells: AtomicBool,
}

impl VirtualBackend {
    pub fn new(dir: PathBuf) -> Self {
        // Goes on after the jobs that are there already.
        let jobs = std::fs::read_dir(&dir).into_iter().flatten().flatten();
        let last = jobs.filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok()).max().unwrap_or(0);
        Self {
            dir,
            next: AtomicU32::new(last + 1),
            page_delay_ms: AtomicU32::new(0),
            online: Mutex::new(true),
            trouble: AtomicU32::new(0),
            tells: AtomicBool::new(false),
        }
    }
}

fn choice(id: &str, name: &str) -> Choice {
    Choice::new(id, name)
}

fn feature(id: &str, name: &str, group: FeatureGroup, options: &[(&str, &str)], default: &str) -> Feature {
    Feature {
        id: id.into(),
        name: name.into(),
        group,
        options: options.iter().map(|(i, n)| choice(i, n)).collect(),
        default: Some(default.into()),
        ..Default::default()
    }
}

impl Backend for VirtualBackend {
    fn watch(&self, _changed: Box<dyn Fn() + Send>) -> bool {
        self.tells.load(Ordering::SeqCst)
    }

    fn list(&self) -> Result<Vec<PrinterInfo>> {
        match self.trouble.load(Ordering::SeqCst) {
            1 => return Ok(vec![]),
            2 => bail!("the printing system is not running"),
            _ => {}
        }
        let state = if *self.online.lock().unwrap() { PrinterState::Ready } else { PrinterState::Offline };
        let faults: &[&str] = if self.dir.join("faults").exists() { &[HANGING_PRINTER, CRASHING_PRINTER] } else { &[] };
        Ok(faults
            .iter()
            .chain(&[COLOR_PRINTER, RECEIPT_PRINTER])
            .enumerate()
            .map(|(i, name)| PrinterInfo {
                id: crate::printer_id(name),
                name: name.to_string(),
                model: "Jambatan Virtual".into(),
                port: self.dir.display().to_string(),
                connection: "virtual".into(),
                is_default: i == faults.len(),
                state,
                ..Default::default()
            })
            .collect())
    }

    fn user_defaults(&self, printer: &str) -> Result<Option<Vec<u8>>> {
        self.caps(printer).map(|_| None)
    }

    fn caps(&self, printer: &str) -> Result<Caps> {
        match printer {
            HANGING_PRINTER => std::thread::sleep(std::time::Duration::from_secs(3600)),
            CRASHING_PRINTER => std::process::abort(),
            _ => {}
        }
        if printer == RECEIPT_PRINTER {
            return Ok(Caps {
                features: vec![feature(
                    "vendor:Cutter",
                    "Paper cutter",
                    FeatureGroup::Finishing,
                    &[("none", "No cut"), ("full", "Full cut")],
                    "full",
                )],
                media: vec![Media { id: "80x297".into(), name: "80 × 297 mm".into(), w_um: 80_000, h_um: 297_000, blocked: false }],
                default_media: Some(MediaSize::mm(80.0, 297.0)),
                custom_media: Some(CustomMedia { min_w_um: 48_000, max_w_um: 80_000, min_h_um: 30_000, max_h_um: 3_000_000 }),
                max_copies: 99,
                ..Default::default()
            });
        }
        ensure!(printer == COLOR_PRINTER, "no such printer");
        Ok(Caps {
            features: vec![
                feature(f::COLOR, "Colour", FeatureGroup::Color, &[(f::COLOR_ON, "Colour"), (f::COLOR_OFF, "Black and white")], f::COLOR_ON),
                feature("vendor:ColorTone", "Colour tone", FeatureGroup::Color, &[("natural", "Natural"), ("vivid", "Vivid"), ("icc", "Host ICC profile")], "icc"),
                feature(f::DUPLEX, "Two-sided", FeatureGroup::Layout, &[(f::ONE_SIDED, "Off"), (f::LONG_EDGE, "Long edge"), (f::SHORT_EDGE, "Short edge")], f::LONG_EDGE),
                feature(f::TRAY, "Paper source", FeatureGroup::Paper, &[("7", "Automatic"), ("1", "Tray 1"), ("257", "Rear feed")], "7"),
                feature(f::MEDIA_TYPE, "Paper type", FeatureGroup::Paper, &[("1", "Plain"), ("3", "Glossy")], "1"),
                Feature {
                    value: Some(ValueKind::Number { min: -5.0, max: 5.0, whole: true, unit: String::new() }),
                    default: Some("Custom.0".into()),
                    ..feature("vendor:Density", "Density", FeatureGroup::Quality, &[], "")
                },
                Feature {
                    value: Some(ValueKind::Text { min: 4, max: 8, digits: true, secret: true }),
                    ..feature("vendor:UserCode", "User code", FeatureGroup::Other, &[("None", "None")], "None")
                },
            ],
            media: [("9", "A4", 210_000, 297_000), ("11", "A5", 148_000, 210_000), ("1", "Letter", 215_900, 279_400)]
                .map(|(id, name, w_um, h_um)| Media { id: id.into(), name: name.into(), w_um, h_um, blocked: false })
                .to_vec(),
            default_media: Some(MediaSize::mm(210.0, 297.0)),
            custom_media: Some(CustomMedia { min_w_um: 55_000, max_w_um: 216_000, min_h_um: 89_000, max_h_um: 1_200_000 }),
            max_copies: 99,
            margins_um: [3_000; 4],
            presets: vec![],
        })
    }

    fn caps_with(&self, printer: &str, settings: &Settings, _preset: Option<&[u8]>) -> Result<Caps> {
        let mut caps = self.caps(printer)?;
        for f in &mut caps.features {
            if let Some(v) = settings.features.get(&f.id).filter(|v| f.accepts(v)) {
                f.default = Some(v.clone());
            }
        }
        // Photo paper goes through once only.
        let photo = caps.feature(f::MEDIA_TYPE).is_some_and(|m| m.default.as_deref() == Some("3"));
        if let Some(d) = caps.features.iter_mut().find(|x| photo && x.id == f::DUPLEX) {
            d.options.iter_mut().filter(|o| o.id != f::ONE_SIDED).for_each(|o| o.blocked = true);
        }
        Ok(caps)
    }

    fn print(&self, req: &PrintRequest<'_>) -> Result<PrintOutcome> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let dir = self.dir.join(format!("{id:04}"));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("job.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "printer": req.printer,
                "document": req.doc_name,
                "settings": req.settings,
                "preset": req.preset.map(String::from_utf8_lossy),
            }))?,
        )?;
        let caps = self.caps(req.printer)?;
        let mut warnings = Vec::new();
        for (k, v) in &req.settings.features {
            if !caps.has_option(k, v) {
                warnings.push(format!("{k}={v}"));
            }
        }
        if req.format == DocFormat::Raw {
            std::fs::copy(req.document, dir.join("raw.bin"))?;
            return Ok(PrintOutcome { spool_id: Some(id), warnings });
        }
        let doc = Document::open(req.document, req.format)?;
        let pages = parse_pages(&req.settings.pages, doc.page_count())?;
        let base = caps.default_media.clone().expect("virtual printers have a default");
        let mono = req.settings.features.get(f::COLOR).is_some_and(|c| c == f::COLOR_OFF);
        let mut paper = PngPaper { doc: &doc, req, caps: &caps, base, dir, mono, n: 0, size: (0, 0), rows: vec![], delay: self.page_delay_ms.load(Ordering::Relaxed) };
        doc.draw(&pages, req.settings, &mut paper)?;
        Ok(PrintOutcome { spool_id: Some(id), warnings })
    }

    fn spool_state(&self, _printer: &str, _spool_id: u32) -> Result<SpoolState> {
        Ok(if *self.online.lock().unwrap() { SpoolState::Finished } else { SpoolState::Active("Printer is offline".into()) })
    }

    fn cancel(&self, _printer: &str, _spool_id: u32) -> Result<()> {
        Ok(())
    }
}

struct PngPaper<'a> {
    doc: &'a Document,
    req: &'a PrintRequest<'a>,
    caps: &'a Caps,
    base: MediaSize,
    dir: PathBuf,
    mono: bool,
    n: usize,
    size: (u32, u32),
    rows: Vec<u8>,
    delay: u32,
}

impl PageSink for PngPaper<'_> {
    fn begin(&mut self, index: usize) -> Result<Sheet> {
        self.req.check_cancelled()?;
        let s = self.req.settings;
        let want = if s.media_from_document {
            let (w, h) = self.doc.page_size(index);
            MediaSize { w_um: w as u32, h_um: h as u32, name: None }
        } else {
            s.media.clone().unwrap_or(self.base.clone())
        };
        if let Some(problem) = self.caps.media_problem(&want) {
            bail!(problem);
        }
        let (w, h) = match self.caps.find_media(&want) {
            Some(m) => (m.w_um, m.h_um),
            None => self.caps.custom_media.and_then(|c| c.fit(want.w_um, want.h_um)).unwrap_or((want.w_um, want.h_um)),
        };
        let [l, t, r, b] = self.caps.margins_um;
        let sheet = Sheet {
            paper_w: w as f64,
            paper_h: h as f64,
            off_x: l as f64,
            off_y: t as f64,
            area_w: (w - l - r) as f64,
            area_h: (h - t - b) as f64,
            dpi_x: 100.0,
            dpi_y: 100.0,
        };
        self.size = (sheet.px_w(), sheet.px_h());
        self.rows.clear();
        Ok(sheet)
    }

    fn band(&mut self, _: u32, r: &Raster) -> Result<()> {
        self.rows.extend_from_slice(r.rgba());
        Ok(())
    }

    fn end(&mut self) -> Result<()> {
        std::thread::sleep(std::time::Duration::from_millis(self.delay as u64));
        if self.mono {
            for p in self.rows.chunks_exact_mut(4) {
                let y = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
                p[..3].fill(y as u8);
            }
        }
        self.n += 1;
        let file = self.dir.join(format!("page-{:03}.png", self.n));
        image::save_buffer(file, &self.rows, self.size.0, self.size.1, image::ColorType::Rgba8)?;
        Ok(())
    }
}
