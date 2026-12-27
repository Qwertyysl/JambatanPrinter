//! Applies settings and draws pages on a printer device context.

use super::devmode::DevMode;
use super::provider::Provider;
use super::{Printer, last_error, wide};
use crate::layout::Sheet;
use crate::render::{Document, PageSink, Raster, render_dpi};
use crate::{PrintOutcome, PrintRequest, ticket};
use ::windows::Win32::Foundation::{RECTL, SIZE};
use ::windows::Win32::Graphics::Gdi::*;
use ::windows::Win32::Graphics::Printing::*;
use ::windows::Win32::Storage::Xps::*;
use ::windows::Win32::UI::ColorSystem::{ICM_ON, LCS_sRGB, SetICMMode};
use ::windows::core::{PCWSTR, PWSTR, w};
use anyhow::{Result, bail, ensure};
use jambatan_core::std_feature as f;
use jambatan_core::*;

struct Dc(HDC);

impl Drop for Dc {
    fn drop(&mut self) {
        let _ = unsafe { DeleteDC(self.0) };
    }
}

impl Dc {
    fn new(p: &Printer, d: &DevMode) -> Result<Self> {
        let dc = unsafe { CreateDCW(w!("WINSPOOL"), p.name(), PCWSTR::null(), Some(d.as_ptr())) };
        ensure!(!dc.is_invalid(), last_error("the driver cannot start with these settings"));
        Ok(Self(dc))
    }

    fn cap(&self, i: GET_DEVICE_CAPS_INDEX) -> i32 {
        unsafe { GetDeviceCaps(Some(self.0), i) }
    }
}

/// The paper and printable area as the driver sees them, plus how many
/// device pixels one drawn pixel covers.
#[derive(Clone, Copy)]
pub struct Metrics {
    pub paper_w: f64,
    pub paper_h: f64,
    pub off_x: f64,
    pub off_y: f64,
    pub area_w: f64,
    pub area_h: f64,
    dpi: (u32, u32),
    area_px: (u32, u32),
}

impl Metrics {
    fn of(dc: &Dc) -> Result<Self> {
        let (dx, dy) = (dc.cap(LOGPIXELSX), dc.cap(LOGPIXELSY));
        ensure!(dx > 0 && dy > 0, "the driver reports no resolution");
        let x = |i| dc.cap(i).max(0) as f64 * 25_400.0 / dx as f64;
        let y = |i| dc.cap(i).max(0) as f64 * 25_400.0 / dy as f64;
        let m = Self {
            paper_w: x(PHYSICALWIDTH),
            paper_h: y(PHYSICALHEIGHT),
            off_x: x(PHYSICALOFFSETX),
            off_y: y(PHYSICALOFFSETY),
            area_w: x(HORZRES),
            area_h: y(VERTRES),
            dpi: (dx as u32, dy as u32),
            area_px: (dc.cap(HORZRES).max(0) as u32, dc.cap(VERTRES).max(0) as u32),
        };
        ensure!(m.area_px.0 > 0 && m.area_px.1 > 0 && m.paper_w > 0.0, "the driver reports no paper size");
        Ok(m)
    }

    fn is_size(&self, w_um: u32, h_um: u32) -> bool {
        let near = |a: f64, b: u32| (a - b as f64).abs() <= 1_500.0;
        (near(self.paper_w, w_um) && near(self.paper_h, h_um)) || (near(self.paper_w, h_um) && near(self.paper_h, w_um))
    }
}

pub fn measure(p: &Printer, d: &DevMode) -> Result<Metrics> {
    Metrics::of(&Dc::new(p, d)?)
}

fn checked(p: &Printer, d: &DevMode) -> Result<DevMode> {
    Ok(p.document_properties(Some(d), None)?.unwrap_or_else(|| d.clone()))
}

/// Puts the wanted changes on top of the host's settings.
fn apply(p: &Printer, mut dm: DevMode, s: &Settings, warnings: &mut Vec<String>) -> Result<DevMode> {
    if s.features.is_empty() {
        // Nothing changed: the host's settings go to the printer as they are.
        return Ok(dm);
    }
    let vendor: Vec<(&str, &str)> =
        s.features.iter().filter(|(k, _)| k.starts_with("pt:")).map(|(k, v)| (k.as_str(), v.as_str())).collect();
    if !vendor.is_empty() {
        let merged = Provider::open(p).and_then(|pt| {
            let base = pt.ticket(&dm)?;
            let (delta, unknown) = ticket::delta(&pt.capabilities(&base)?, &vendor)?;
            let result = pt.merge(&base, &delta)?;
            let got = ticket::selected(&result)?;
            let mut refused = unknown;
            for (k, v) in &vendor {
                let item = format!("{k}={v}");
                if got.get(&k[3..]).map(String::as_str) != Some(v) && !refused.contains(&item) {
                    refused.push(item);
                }
            }
            Ok((pt.devmode(&result)?, refused))
        });
        match merged {
            Ok((d, refused)) => {
                dm = d;
                warnings.extend(refused);
            }
            Err(e) => {
                tracing::warn!("driver settings not applied: {e:#}");
                warnings.extend(vendor.iter().map(|(k, v)| format!("{k}={v}")));
            }
        }
    }
    // The plain settings go last, so that they win.
    let std: Vec<_> = s.features.iter().filter(|(k, _)| !k.starts_with("pt:")).collect();
    for (k, v) in &std {
        if dm.set(k, v).is_none() {
            warnings.push(format!("{k}={v}"));
        }
    }
    let dm = checked(p, &dm)?;
    for (k, v) in std {
        let item = format!("{k}={v}");
        if dm.get(k).as_ref() != Some(v) && !warnings.contains(&item) {
            warnings.push(item);
        }
    }
    Ok(dm)
}

/// Selects a paper size: the driver's own paper first, then a custom size,
/// then a form registered with Windows.
fn set_media(p: &Printer, dm: &DevMode, caps: &Caps, size: &MediaSize) -> Result<DevMode> {
    if let Some(m) = caps.find_media(size) {
        let mut d = dm.clone();
        d.set_paper(m.id.parse()?);
        return checked(p, &d);
    }
    let (w, h) = match &caps.custom_media {
        Some(c) => match c.fit(size.w_um, size.h_um) {
            Some(s) => s,
            None => bail!(caps.media_problem(size).unwrap_or_default()),
        },
        // The driver gives no range. Ask it anyway and look at the result.
        None => (size.w_um, size.h_um),
    };
    if let Some(d) = with_size(p, dm, w, h) {
        return Ok(d);
    }
    let fits = |d: &DevMode| measure(p, d).is_ok_and(|m| m.is_size(w, h));
    match custom_by_ticket(p, dm, w, h) {
        Ok(d) if fits(&d) => return Ok(d),
        Ok(_) => tracing::info!("the driver took the size in its ticket but not for printing"),
        Err(e) => tracing::info!("no custom size through the ticket: {e:#}"),
    }
    let name = format!("Jambatan {}x{} mm", w as f64 / 1000.0, h as f64 / 1000.0);
    if let Err(e) = add_form(p, &name, w, h) {
        tracing::info!("cannot register the paper size: {e:#}");
    }
    // The driver notices new forms after a moment, and only for programs that
    // open the printer anew.
    let title = String::from_utf16_lossy(&p.name[..p.name.len() - 1]);
    let mut listed: Option<u16> = None;
    for _ in 0..10 {
        let again = Printer::open(&title)?;
        listed = again.papers(None).into_iter().find(|m| m.name == name).and_then(|m| m.id.parse().ok());
        if listed.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    for id in [listed, Some(DMPAPER_USER as u16)].into_iter().flatten() {
        let mut d = dm.clone();
        d.set_paper(id);
        d.set_form_name(&name);
        if let Ok(d) = checked(p, &d)
            && fits(&d)
        {
            return Ok(d);
        }
    }
    tracing::info!(?listed, form = form_exists(p, &name), "the driver did not take the paper");
    bail!(
        "the printer driver refused a paper size of {} × {} mm",
        w as f64 / 1000.0,
        h as f64 / 1000.0
    )
}

/// Asks for a size directly, and looks whether the paper really gets it.
pub(super) fn with_size(p: &Printer, dm: &DevMode, w: u32, h: u32) -> Option<DevMode> {
    let mut d = dm.clone();
    if !d.set_custom_paper(w, h) {
        return None;
    }
    let d = checked(p, &d).ok()?;
    measure(p, &d).is_ok_and(|m| m.is_size(w, h)).then_some(d)
}

/// Newer drivers keep a custom size among their own settings, which only
/// they can fill in from a PrintTicket.
fn custom_by_ticket(p: &Printer, dm: &DevMode, w: u32, h: u32) -> Result<DevMode> {
    let pt = Provider::open(p)?;
    let base = pt.ticket(dm)?;
    let (delta, unknown) = ticket::custom_media(&pt.capabilities(&base)?, w, h)?;
    ensure!(unknown.is_empty(), "the driver does not offer {}", unknown.join(", "));
    checked(p, &pt.devmode(&pt.merge(&base, &delta)?)?)
}

pub(super) fn size_in_ticket(p: &Printer, dm: &DevMode, w: u32, h: u32) -> bool {
    let asked = || -> Result<bool> {
        let pt = Provider::open(p)?;
        Ok(ticket::custom_media(&pt.capabilities(&pt.ticket(dm)?)?, w, h)?.1.is_empty())
    };
    asked().unwrap_or(false)
}

/// Registers a paper size with Windows. Needs administrator rights, which the
/// Jambatan service has.
fn add_form(p: &Printer, name: &str, w: u32, h: u32) -> Result<()> {
    let printer = String::from_utf16_lossy(&p.name[..p.name.len() - 1]);
    let admin = Printer::open_as(&printer, Some(PRINTER_ALL_ACCESS))?;
    let mut n = wide(name);
    let form = FORM_INFO_1W {
        Flags: FORM_USER,
        pName: PWSTR(n.as_mut_ptr()),
        Size: SIZE { cx: w as i32, cy: h as i32 },
        ImageableArea: RECTL { left: 0, top: 0, right: w as i32, bottom: h as i32 },
    };
    let ok = unsafe { AddFormW(admin.handle, 1, std::ptr::from_ref(&form).cast()) }.as_bool();
    let e = std::io::Error::last_os_error();
    // 80: it exists already, which is just as good.
    ensure!(ok || e.raw_os_error() == Some(80), e);
    Ok(())
}

fn form_exists(p: &Printer, name: &str) -> bool {
    let name = wide(name);
    let mut need = 0;
    let _ = unsafe { GetFormW(p.handle, PCWSTR(name.as_ptr()), 1, None, &mut need) };
    need > 0
}

struct Paper<'a> {
    p: &'a Printer,
    req: &'a PrintRequest<'a>,
    doc: &'a Document,
    caps: Caps,
    dc: Dc,
    dm: DevMode,
    sheets: usize,
    mono: bool,
    icm: bool,
    /// Device pixels per drawn pixel.
    k: (u32, u32),
    metrics: Metrics,
    current: Option<(u32, u32)>,
    open: bool,
}

fn page_media(doc: &Document, i: usize) -> MediaSize {
    let (w, h) = doc.page_size(i);
    // PDF sizes are in points; whole tenths of a millimetre read better and
    // are all that Windows can express.
    let round = |v: f64| (v / 100.0).round() as u32 * 100;
    MediaSize { w_um: round(w), h_um: round(h), name: None }
}

impl Paper<'_> {
    fn prepare_dc(&self) {
        unsafe {
            SetStretchBltMode(self.dc.0, HALFTONE);
            let _ = SetBrushOrgEx(self.dc.0, 0, 0, None);
            if self.icm {
                SetICMMode(self.dc.0, ICM_ON);
            }
        }
    }

    fn blank_page(&mut self) -> Result<()> {
        ensure!(unsafe { StartPage(self.dc.0) } > 0, last_error("cannot start a page"));
        ensure!(unsafe { EndPage(self.dc.0) } > 0, last_error("cannot finish a page"));
        Ok(())
    }
}

impl PageSink for Paper<'_> {
    fn begin(&mut self, index: usize) -> Result<Sheet> {
        self.req.check_cancelled()?;
        if self.req.settings.media_from_document {
            let m = page_media(self.doc, index);
            if self.current != Some((m.w_um, m.h_um)) {
                if self.current.is_some() {
                    self.dm = set_media(self.p, &self.dm, &self.caps, &m)?;
                    let r = unsafe { ResetDCW(self.dc.0, self.dm.as_ptr()) };
                    ensure!(!r.is_invalid(), last_error("the driver cannot change paper between pages"));
                    self.metrics = Metrics::of(&self.dc)?;
                }
                self.current = Some((m.w_um, m.h_um));
            }
        }
        ensure!(unsafe { StartPage(self.dc.0) } > 0, last_error("cannot start a page"));
        self.open = true;
        // StartPage resets the device context on some systems.
        self.prepare_dc();
        let m = &self.metrics;
        let dpi = (render_dpi(m.dpi.0, self.sheets), render_dpi(m.dpi.1, self.sheets));
        self.k = (m.dpi.0 / dpi.0, m.dpi.1 / dpi.1);
        let real = (m.dpi.0 as f64 / self.k.0 as f64, m.dpi.1 as f64 / self.k.1 as f64);
        Ok(Sheet {
            paper_w: m.paper_w,
            paper_h: m.paper_h,
            off_x: m.off_x,
            off_y: m.off_y,
            // Whole drawn pixels, so that tiles meet exactly.
            area_w: m.area_px.0.div_ceil(self.k.0) as f64 * 25_400.0 / real.0,
            area_h: m.area_px.1.div_ceil(self.k.1) as f64 * 25_400.0 / real.1,
            dpi_x: real.0,
            dpi_y: real.1,
        })
    }

    fn band(&mut self, y: u32, r: &Raster) -> Result<()> {
        const TILE: u32 = 256;
        let stride = r.width as usize * 4;
        for (i, rows) in r.rgba().chunks(stride * TILE as usize).enumerate() {
            self.req.check_cancelled()?;
            if let Some(t) = Tile::cut(rows, r.width as usize, self.mono) {
                let x = t.x as u32;
                self.blit(&t, x, y + i as u32 * TILE + t.y as u32)?;
            }
        }
        Ok(())
    }

    fn end(&mut self) -> Result<()> {
        self.open = false;
        ensure!(unsafe { EndPage(self.dc.0) } > 0, last_error("cannot finish a page"));
        Ok(())
    }
}

/// The part of some rows that is not blank, as a bottom-up bitmap.
struct Tile {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    gray: bool,
    bits: Vec<u8>,
}

impl Tile {
    fn cut(rows: &[u8], width: usize, mono: bool) -> Option<Self> {
        let blank = |p: &[u8]| p[0] == 255 && p[1] == 255 && p[2] == 255;
        let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, usize::MAX, 0);
        let mut gray = true;
        for (y, row) in rows.chunks_exact(width * 4).enumerate() {
            let Some(first) = row.chunks_exact(4).position(|p| !blank(p)) else { continue };
            let last = width - 1 - row.chunks_exact(4).rev().position(|p| !blank(p)).unwrap_or(0);
            (x0, x1) = (x0.min(first), x1.max(last));
            (y0, y1) = (y0.min(y), y);
            gray = gray && (mono || row[first * 4..=last * 4 + 3].chunks_exact(4).all(|p| p[0] == p[1] && p[1] == p[2]));
        }
        if y0 == usize::MAX {
            return None;
        }
        let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
        let line = (w * if gray { 1 } else { 3 }).next_multiple_of(4);
        let mut bits = vec![0u8; line * h];
        for (n, out) in bits.chunks_exact_mut(line).enumerate() {
            let y = y1 - n;
            let row = &rows[(y * width + x0) * 4..][..w * 4];
            if gray {
                for (d, p) in out.iter_mut().zip(row.chunks_exact(4)) {
                    *d = ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114 + 500) / 1000) as u8;
                }
            } else {
                for (d, p) in out.chunks_exact_mut(3).zip(row.chunks_exact(4)) {
                    d.copy_from_slice(&[p[2], p[1], p[0]]);
                }
            }
        }
        Some(Self { x: x0, y: y0, w, h, gray, bits })
    }
}

/// A bitmap header with room for a grey palette behind it.
#[repr(C)]
struct Info {
    head: BITMAPV5HEADER,
    palette: [u32; 256],
}
#[repr(C)]
struct PlainInfo {
    head: BITMAPINFOHEADER,
    palette: [u32; 256],
}

impl Paper<'_> {
    fn blit(&self, t: &Tile, x: u32, y: u32) -> Result<()> {
        let palette = std::array::from_fn(|i| i as u32 * 0x01_01_01);
        let bits = if t.gray { 8 } else { 24 };
        let colors = if t.gray { 256 } else { 0 };
        // Colour profiles only apply to bitmaps that say what they contain.
        let tagged = Info {
            head: BITMAPV5HEADER {
                bV5Size: size_of::<BITMAPV5HEADER>() as u32,
                bV5Width: t.w as i32,
                bV5Height: t.h as i32,
                bV5Planes: 1,
                bV5BitCount: bits,
                bV5Compression: BI_RGB,
                bV5SizeImage: t.bits.len() as u32,
                bV5ClrUsed: colors,
                bV5CSType: LCS_sRGB.0 as u32,
                bV5Intent: LCS_GM_IMAGES as u32,
                ..Default::default()
            },
            palette,
        };
        let plain = PlainInfo {
            head: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: t.w as i32,
                biHeight: t.h as i32,
                biPlanes: 1,
                biBitCount: bits,
                biCompression: BI_RGB.0,
                biSizeImage: t.bits.len() as u32,
                biClrUsed: colors,
                ..Default::default()
            },
            palette,
        };
        let info: *const BITMAPINFO =
            if self.icm { std::ptr::from_ref(&tagged).cast() } else { std::ptr::from_ref(&plain).cast() };
        let n = unsafe {
            StretchDIBits(
                self.dc.0,
                (x * self.k.0) as i32,
                (y * self.k.1) as i32,
                (t.w as u32 * self.k.0) as i32,
                (t.h as u32 * self.k.1) as i32,
                0,
                0,
                t.w as i32,
                t.h as i32,
                Some(t.bits.as_ptr().cast()),
                info,
                DIB_RGB_COLORS,
                SRCCOPY,
            )
        };
        ensure!(n > 0, last_error("the printer driver stopped accepting data"));
        Ok(())
    }
}

/// The driver's settings after these choices, as printing would use them.
pub fn preview(p: &Printer, base: DevMode, s: &Settings) -> Result<DevMode> {
    let dm = apply(p, base, s, &mut vec![])?;
    let caps = Caps { media: p.papers(Some(&dm)), ..Default::default() };
    match s.media.as_ref().filter(|m| caps.find_media(m).is_some()) {
        Some(m) => set_media(p, &dm, &caps, m),
        None => Ok(dm),
    }
}

pub fn print(p: &Printer, base: DevMode, req: &PrintRequest<'_>, mut warnings: Vec<String>) -> Result<PrintOutcome> {
    let s = req.settings;
    let doc = Document::open(req.document, req.format)?;
    let pages = parse_pages(&s.pages, doc.page_count())?;
    let mut dm = apply(p, base, s, &mut warnings)?;
    // Some drivers ignore this wish. Drawing in grey honours it anyway.
    let mono = s.features.get(f::COLOR).is_some_and(|c| c == f::COLOR_OFF);
    warnings.retain(|w| w != "color=mono");

    let media = p.papers(Some(&dm));
    let caps = Caps { custom_media: p.custom_range(&dm, &media), media, ..Default::default() };
    let first = if s.media_from_document { Some(page_media(&doc, pages[0])) } else { s.media.clone() };
    if let Some(m) = &first {
        dm = set_media(p, &dm, &caps, m)?;
    }

    // Copies: the driver makes them if it can, otherwise the pages repeat.
    let copies = s.copies.unwrap_or_else(|| dm.copies()).clamp(1, 999);
    let mut rounds = 1;
    if copies != dm.copies() || s.features.contains_key(f::COLLATE) {
        if copies <= p.number(DC_COPIES, Some(&dm)).max(1) as u32 {
            dm.set_copies(copies);
            if copies > 1 && !s.features.contains_key(f::COLLATE) && p.number(DC_COLLATE, Some(&dm)) == 1 {
                dm.set(f::COLLATE, "on");
            }
        } else {
            dm.set_copies(1);
            rounds = copies;
        }
        dm = checked(p, &dm)?;
        if rounds == 1 && dm.copies() != copies {
            dm.set_copies(1);
            dm = checked(p, &dm)?;
            rounds = copies;
        }
    }

    let dc = Dc::new(p, &dm)?;
    let metrics = Metrics::of(&dc)?;
    let two_sided = dm.get(f::DUPLEX).is_some_and(|d| d != f::ONE_SIDED);
    let mut paper = Paper {
        p,
        req,
        doc: &doc,
        caps,
        dc,
        mono: mono || dm.get(f::COLOR).is_some_and(|c| c == f::COLOR_OFF),
        icm: dm.uses_system_color(),
        dm,
        sheets: pages.len(),
        k: (1, 1),
        metrics,
        current: None,
        open: false,
    };
    if let Some(m) = first.filter(|_| s.media_from_document) {
        paper.current = Some((m.w_um, m.h_um));
    }

    let title = wide(req.doc_name);
    let output = req.output.as_ref().map(|o| wide(&o.to_string_lossy()));
    let info = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: PCWSTR(title.as_ptr()),
        lpszOutput: output.as_ref().map_or(PCWSTR::null(), |o| PCWSTR(o.as_ptr())),
        ..Default::default()
    };
    let id = unsafe { StartDocW(paper.dc.0, &info) };
    ensure!(id > 0, last_error("the printer does not accept the job"));
    let mut draw = || -> Result<()> {
        for round in 0..rounds {
            if round > 0 && two_sided && pages.len() % 2 == 1 {
                // The next copy must start on a new sheet.
                paper.blank_page()?;
            }
            doc.draw(&pages, s, &mut paper)?;
        }
        Ok(())
    };
    let drawn = draw();
    if let Err(e) = drawn {
        unsafe { AbortDoc(paper.dc.0) };
        return Err(e);
    }
    ensure!(unsafe { EndDoc(paper.dc.0) } > 0, last_error("cannot finish the job"));
    Ok(PrintOutcome { spool_id: Some(id as u32), warnings })
}
