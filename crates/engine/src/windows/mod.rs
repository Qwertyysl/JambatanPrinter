//! Windows: the installed driver decides everything. Jobs start from the
//! host's saved driver settings, change only what the user changed, and are
//! drawn through GDI so that every kind of driver works.

mod devmode;
mod gdi;
mod provider;

use crate::ticket;
use crate::{Backend, PrintOutcome, PrintRequest, SpoolState};
use ::windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, GetLastError, HANDLE, HWND, POINT, WAIT_OBJECT_0};
use ::windows::Win32::Graphics::Gdi::*;
use ::windows::Win32::Graphics::Printing::*;
use ::windows::Win32::Storage::Xps::*;
use ::windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};
use ::windows::core::{PCWSTR, PWSTR};
use anyhow::{Context, Result, bail, ensure};
use devmode::DevMode;
use jambatan_core::std_feature as f;
use jambatan_core::*;
use provider::Provider;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().filter(|c| *c != 0).chain([0]).collect()
}

fn text(p: PWSTR) -> String {
    if p.is_null() { String::new() } else { unsafe { p.to_string() }.unwrap_or_default() }
}

fn last_error(what: &str) -> anyhow::Error {
    anyhow::anyhow!("{what}: {}", std::io::Error::last_os_error())
}

/// Aligned memory for structures the system writes with their strings behind
/// them.
struct Buffer(Vec<u64>);

impl Buffer {
    fn new(bytes: u32) -> Self {
        Self(vec![0; (bytes as usize).div_ceil(8)])
    }
    fn bytes(&mut self) -> &mut [u8] {
        let len = self.0.len() * 8;
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast(), len) }
    }
    /// # Safety
    /// The system must have filled in `n` structures of type `T`.
    unsafe fn items<T>(&self, n: usize) -> &[T] {
        assert!(n * size_of::<T>() <= self.0.len() * 8);
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast(), n) }
    }
}

/// Makes Windows start to print a job only once it has all of it. Needs an
/// administrator or the system.
pub fn print_after_spooling(printer: &str) -> Result<()> {
    let p = Printer::open_as(printer, Some(PRINTER_ALL_ACCESS))?;
    let mut need = 0;
    let _ = unsafe { GetPrinterW(p.handle, 5, None, &mut need) };
    let mut buf = Buffer::new(need);
    unsafe { GetPrinterW(p.handle, 5, Some(buf.bytes()), &mut need) }?;
    let mut info = unsafe { buf.items::<PRINTER_INFO_5W>(1) }[0];
    if info.Attributes & PRINTER_ATTRIBUTE_QUEUED == 0 {
        info.Attributes |= PRINTER_ATTRIBUTE_QUEUED;
        unsafe { SetPrinterW(p.handle, 5, Some(std::ptr::from_ref(&info).cast()), 0) }.context("Windows did not take the setting")?;
    }
    Ok(())
}

pub(crate) struct Printer {
    handle: PRINTER_HANDLE,
    name: Vec<u16>,
    port: Vec<u16>,
}

impl Drop for Printer {
    fn drop(&mut self) {
        let _ = unsafe { ClosePrinter(self.handle) };
    }
}

impl Printer {
    fn open(name: &str) -> Result<Self> {
        let mut p = Self::open_as(name, None)?;
        p.port = wide(&p.info(|i| text(i.pPortName))?);
        Ok(p)
    }

    fn open_as(name: &str, access: Option<PRINTER_ACCESS_RIGHTS>) -> Result<Self> {
        let name = wide(name);
        let mut handle = PRINTER_HANDLE::default();
        let defaults = access.map(|a| PRINTER_DEFAULTSW { DesiredAccess: a, ..Default::default() });
        unsafe {
            OpenPrinterW(PCWSTR(name.as_ptr()), &mut handle, defaults.as_ref().map(std::ptr::from_ref))
                .context("cannot open the printer")?;
        }
        Ok(Self { handle, name, port: vec![0] })
    }

    /// The print server of this computer.
    fn server() -> Result<Self> {
        let mut handle = PRINTER_HANDLE::default();
        unsafe { OpenPrinterW(PCWSTR::null(), &mut handle, None) }.context("cannot reach the print spooler")?;
        Ok(Self { handle, name: vec![0], port: vec![0] })
    }

    fn info<T>(&self, read: impl FnOnce(&PRINTER_INFO_2W) -> T) -> Result<T> {
        let mut need = 0;
        let _ = unsafe { GetPrinterW(self.handle, 2, None, &mut need) };
        let mut buf = Buffer::new(need);
        unsafe { GetPrinterW(self.handle, 2, Some(buf.bytes()), &mut need) }?;
        Ok(read(&unsafe { buf.items::<PRINTER_INFO_2W>(1) }[0]))
    }

    fn name(&self) -> PCWSTR {
        PCWSTR(self.name.as_ptr())
    }

    /// Runs DocumentProperties, which lets the driver check and complete the
    /// settings. `None`: the person closed the window without saving.
    fn document_properties(&self, input: Option<&DevMode>, prompt: Option<HWND>) -> Result<Option<DevMode>> {
        let size = unsafe { DocumentPropertiesW(None, self.handle, self.name(), None, None, 0) };
        ensure!(size > 0, last_error("the driver does not answer"));
        let mut out = DevMode::with_capacity(size as usize);
        let mut mode = DM_OUT_BUFFER.0;
        if input.is_some() {
            mode |= DM_MODIFY.0;
        }
        if prompt.is_some() {
            mode |= DM_PROMPT.0;
        }
        let r = unsafe {
            DocumentPropertiesW(
                prompt,
                self.handle,
                self.name(),
                Some(out.as_mut_ptr()),
                input.map(|d| d.as_ptr()),
                mode,
            )
        };
        match r {
            1 => Ok(Some(out)),
            2 if prompt.is_some() => Ok(None),
            _ => Err(last_error("the driver refused the settings")),
        }
    }

    fn driver_default(&self) -> Result<DevMode> {
        self.document_properties(None, None)?.context("no settings")
    }

    /// Lists of some drivers depend on the settings, so they are passed along.
    fn number(&self, what: PRINTER_DEVICE_CAPABILITIES, dm: Option<&DevMode>) -> i32 {
        unsafe { DeviceCapabilitiesW(self.name(), PCWSTR(self.port.as_ptr()), what, None, dm.map(DevMode::as_ptr)) }
    }

    fn array<T: Copy + Default>(&self, what: PRINTER_DEVICE_CAPABILITIES, per_item: usize, dm: Option<&DevMode>) -> Vec<T> {
        let n = self.number(what, dm);
        if n <= 0 {
            return vec![];
        }
        // A little room, because some drivers add an entry between the calls.
        let mut v = vec![T::default(); (n as usize + 8) * per_item];
        let got = unsafe {
            DeviceCapabilitiesW(
                self.name(),
                PCWSTR(self.port.as_ptr()),
                what,
                Some(PWSTR(v.as_mut_ptr().cast())),
                dm.map(DevMode::as_ptr),
            )
        };
        v.truncate((got.max(0) as usize).min(n as usize + 8) * per_item);
        v
    }

    fn names(&self, what: PRINTER_DEVICE_CAPABILITIES, len: usize, dm: Option<&DevMode>) -> Vec<String> {
        self.array::<u16>(what, len, dm)
            .chunks_exact(len)
            .map(|c| {
                let end = c.iter().position(|c| *c == 0).unwrap_or(len);
                String::from_utf16_lossy(&c[..end]).trim().to_string()
            })
            .collect()
    }

    fn papers(&self, dm: Option<&DevMode>) -> Vec<Media> {
        let ids = self.array::<u16>(DC_PAPERS, 1, dm);
        let sizes = self.array::<POINT>(DC_PAPERSIZE, 1, dm);
        let names = self.names(DC_PAPERNAMES, 64, dm);
        ids.iter()
            .zip(&sizes)
            .enumerate()
            // Some drivers list a "custom size" entry without a real size.
            .filter(|(_, (_, s))| s.x > 100 && s.y > 100)
            .map(|(i, (id, s))| Media {
                id: id.to_string(),
                name: names.get(i).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| format!("Paper {id}")),
                w_um: s.x as u32 * 100,
                h_um: s.y as u32 * 100,
                blocked: false,
            })
            .collect()
    }

    /// The sizes that a user may type in, if the driver takes any.
    fn custom_range(&self, dm: &DevMode, papers: &[Media]) -> Option<CustomMedia> {
        let now = Some(dm);
        let (lo, hi) = (self.number(DC_MINEXTENT, now), self.number(DC_MAXEXTENT, now));
        // Two 16-bit numbers in tenths of a millimetre: width, then length.
        let split = |v: i32| ((v as u32 & 0xffff) * 100, (v as u32 >> 16) * 100);
        let ((w0, h0), (w1, h1)) = (split(lo), split(hi));
        if lo == -1 || hi == -1 || w1 <= w0 || h1 <= h0 {
            return None;
        }
        // Drivers without custom sizes answer with the smallest and largest of
        // their named papers.
        let beyond = papers.iter().all(|m| m.w_um > w0 + 200)
            || papers.iter().all(|m| m.h_um > h0 + 200)
            || papers.iter().all(|m| m.w_um + 200 < w1)
            || papers.iter().all(|m| m.h_um + 200 < h1);
        // Some are honest about their range and still have no such entry. So
        // the last question is for a size that is not on the list.
        let unlisted = || {
            let size = |i| (w0 + (w1 - w0) / 23 * i, h0 + (h1 - h0) / 23 * i);
            let near = |a: u32, b: u32| a.abs_diff(b) < 5_000;
            let named = |w, h| papers.iter().any(|m| (near(m.w_um, w) && near(m.h_um, h)) || (near(m.w_um, h) && near(m.h_um, w)));
            (4..20).map(size).find(|&(w, h)| !named(w, h))
        };
        let real = beyond
            || self.array::<u16>(DC_PAPERS, 1, now).contains(&(DMPAPER_USER as u16))
            || gdi::size_in_ticket(self, dm, w1, h1)
            || unlisted().is_some_and(|(w, h)| gdi::with_size(self, dm, w, h).is_some());
        real.then_some(CustomMedia { min_w_um: w0, max_w_um: w1, min_h_um: h0, max_h_um: h1 })
    }

    /// Everything the driver offers, with `base` as the current choice.
    fn caps(&self, base: &DevMode) -> Caps {
        let now = Some(base);
        let mut c = Caps { max_copies: self.number(DC_COPIES, now).max(1) as u32, ..Default::default() };
        // Jambatan repeats the pages itself when the driver cannot.
        c.max_copies = c.max_copies.max(999);
        let choice = |id: &str, name: &str| Choice::new(id, name);
        let mut add = |id: &str, name: &str, group, options: Vec<Choice>| {
            if options.len() > 1 {
                c.features.push(Feature { id: id.into(), name: name.into(), group, options, default: base.get(id), ..Default::default() });
            }
        };
        if self.number(DC_COLORDEVICE, now) == 1 {
            add(f::COLOR, "Color", FeatureGroup::Color, vec![choice(f::COLOR_ON, "Color"), choice(f::COLOR_OFF, "Black and white")]);
        }
        if self.number(DC_DUPLEX, now) == 1 {
            add(
                f::DUPLEX,
                "Two-sided",
                FeatureGroup::Layout,
                vec![choice(f::ONE_SIDED, "Off"), choice(f::LONG_EDGE, "Long edge"), choice(f::SHORT_EDGE, "Short edge")],
            );
        }
        let named = |ids: Vec<String>, names: Vec<String>, what: &str| -> Vec<Choice> {
            let mut out: Vec<Choice> = Vec::new();
            for (i, id) in ids.into_iter().enumerate() {
                if out.iter().all(|c| c.id != id) {
                    let name = names.get(i).filter(|n| !n.is_empty()).cloned();
                    out.push(Choice::new(&id, name.unwrap_or_else(|| format!("{what} {id}"))));
                }
            }
            out
        };
        let bins = self.array::<u16>(DC_BINS, 1, now).iter().map(u16::to_string).collect();
        add(f::TRAY, "Paper source", FeatureGroup::Paper, named(bins, self.names(DC_BINNAMES, 24, now), "Tray"));
        let types = self.array::<u32>(DC_MEDIATYPES, 1, now).iter().map(u32::to_string).collect();
        add(f::MEDIA_TYPE, "Paper type", FeatureGroup::Paper, named(types, self.names(DC_MEDIATYPENAMES, 64, now), "Type"));
        let res = self
            .array::<[i32; 2]>(DC_ENUMRESOLUTIONS, 1, now)
            .iter()
            .map(|[x, y]| choice(&format!("{x}x{y}"), &if x == y { format!("{x} dpi") } else { format!("{x} × {y} dpi") }))
            .collect();
        add(f::RESOLUTION, "Resolution", FeatureGroup::Quality, res);
        let mut refused = Vec::new();
        match Provider::open(self).and_then(|p| {
            let t = p.ticket(base)?;
            let all = p.capabilities(&t)?;
            Ok((ticket::vendor_features(&all, &t)?, ticket::refused(&all)?))
        }) {
            Ok((v, r)) => {
                c.features.extend(v);
                refused = r;
            }
            Err(e) => tracing::info!("no driver-specific settings: {e:#}"),
        }

        c.media = self.papers(now);
        c.custom_media = self.custom_range(base, &c.media);
        if let Ok(m) = gdi::measure(self, base) {
            let (w, h) = if base.is_landscape() { (m.paper_h, m.paper_w) } else { (m.paper_w, m.paper_h) };
            let id = base.paper_id();
            let name = c.media.iter().find(|p| p.id == id).map(|p| p.name.clone());
            c.default_media = Some(MediaSize { w_um: w.round() as u32, h_um: h.round() as u32, name });
            c.margins_um = [
                m.off_x,
                m.off_y,
                m.paper_w - m.off_x - m.area_w,
                m.paper_h - m.off_y - m.area_h,
            ]
            .map(|v| v.max(0.0).round() as u32);
        }
        mark(&mut c, &refused);
        c
    }
}

/// Carries what the driver says about its Print Schema options over to the
/// same options in DEVMODE's lists. They share only their display names.
fn mark(c: &mut Caps, refused: &[ticket::Refused]) {
    let about = |features: &'static [&str]| refused.iter().filter(move |r| features.contains(&r.feature.as_str()));
    let state = |rs: Vec<&ticket::Refused>| (!rs.is_empty(), rs.iter().any(|r| r.never));
    let same = |r: &&ticket::Refused, name: &str| !r.name.is_empty() && r.name.eq_ignore_ascii_case(name);
    for feature in &mut c.features {
        let keep = feature.default.clone();
        let look = |o: &Choice| match feature.id.as_str() {
            f::DUPLEX => {
                let name = match o.id.as_str() {
                    f::LONG_EDGE => "psk:TwoSidedLongEdge",
                    f::SHORT_EDGE => "psk:TwoSidedShortEdge",
                    _ => "psk:OneSided",
                };
                state(about(&["psk:JobDuplexAllDocumentsContiguously", "psk:DocumentDuplex"]).filter(|r| r.option == name).collect())
            }
            f::TRAY => state(about(&["psk:PageInputBin", "psk:DocumentInputBin", "psk:JobInputBin"]).filter(|r| same(r, &o.name)).collect()),
            f::MEDIA_TYPE => state(about(&["psk:PageMediaType"]).filter(|r| same(r, &o.name)).collect()),
            _ => (o.blocked, false),
        };
        let marks: Vec<_> = feature.options.iter().map(look).collect();
        let mut marks = marks.into_iter();
        feature.options.retain_mut(|o| {
            let (blocked, never) = marks.next().unwrap_or_default();
            o.blocked = blocked;
            !never || keep.as_ref() == Some(&o.id)
        });
    }
    c.features.retain(|f| f.options.len() > 1 || f.value.is_some());
    c.media.retain_mut(|m| {
        let (blocked, never) = state(about(&["psk:PageMediaSize"]).filter(|r| same(r, &m.name)).collect());
        m.blocked = blocked;
        !never
    });
}

pub struct WindowsBackend {
    state_dir: PathBuf,
    as_service: bool,
}

impl WindowsBackend {
    pub fn new(state_dir: PathBuf, as_service: bool) -> Self {
        Self { state_dir, as_service }
    }

    fn defaults_file(&self, printer: &str) -> PathBuf {
        self.state_dir.join("defaults").join(format!("{}.devmode", crate::printer_id(printer)))
    }

    /// Where every job starts from: the preset if one was picked, then the
    /// settings of the person at this computer, then the driver's own.
    fn base(&self, p: &Printer, name: &str, preset: Option<&[u8]>, warnings: &mut Vec<String>) -> Result<DevMode> {
        let own = p.driver_default()?;
        if let Some(b) = preset {
            match DevMode::from_bytes(b).filter(|d| d.same_driver(&own)) {
                Some(d) => return Ok(d),
                None => warnings.push("the preset was made with another driver version and was ignored".into()),
            }
        }
        if self.as_service
            && let Ok(b) = std::fs::read(self.defaults_file(name))
        {
            match DevMode::from_bytes(&b).filter(|d| d.same_driver(&own)) {
                Some(d) => return Ok(d),
                None => tracing::info!("saved settings belong to an older driver"),
            }
        }
        Ok(own)
    }

    fn print_raw(&self, p: &Printer, req: &PrintRequest<'_>) -> Result<PrintOutcome> {
        let mut title = wide(req.doc_name);
        let mut kind = wide("RAW");
        let mut output = req.output.as_ref().map(|o| wide(&o.to_string_lossy()));
        let info = DOC_INFO_1W {
            pDocName: PWSTR(title.as_mut_ptr()),
            pOutputFile: output.as_mut().map_or(PWSTR::null(), |o| PWSTR(o.as_mut_ptr())),
            pDatatype: PWSTR(kind.as_mut_ptr()),
        };
        let mut file = std::fs::File::open(req.document)?;
        let id = unsafe { StartDocPrinterW(p.handle, 1, &info) };
        ensure!(id != 0, last_error("the printer does not accept raw data"));
        let mut send = || -> Result<()> {
            ensure!(unsafe { StartPagePrinter(p.handle) }.as_bool(), last_error("cannot start"));
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                req.check_cancelled()?;
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                let mut rest = &buf[..n];
                while !rest.is_empty() {
                    let mut done = 0;
                    let ok = unsafe { WritePrinter(p.handle, rest.as_ptr().cast(), rest.len() as u32, &mut done) };
                    ensure!(ok.as_bool() && done > 0, last_error("cannot write to the printer"));
                    rest = &rest[done as usize..];
                }
            }
            unsafe { EndPagePrinter(p.handle) }.ok()?;
            Ok(())
        };
        let sent = send();
        if sent.is_err() {
            let _ = unsafe { SetJobW(p.handle, id, 0, None, JOB_CONTROL_DELETE) };
        }
        let ended = unsafe { EndDocPrinter(p.handle) };
        sent?;
        ensure!(ended.as_bool(), last_error("cannot finish the job"));
        Ok(PrintOutcome { spool_id: Some(id), warnings: vec![] })
    }
}

impl Backend for WindowsBackend {
    fn list(&self) -> Result<Vec<PrinterInfo>> {
        let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        let (mut need, mut n) = (0, 0);
        let mut buf = Buffer::new(0);
        // The list may grow between asking for its size and reading it.
        for _ in 0..4 {
            match unsafe { EnumPrintersW(flags, PCWSTR::null(), 2, Some(buf.bytes()), &mut need, &mut n) } {
                Ok(()) => break,
                Err(_) if need as usize > buf.0.len() * 8 => buf = Buffer::new(need),
                Err(e) => return Err(e).context("cannot list the printers; is the Print Spooler service running?"),
            }
        }
        let mut len = 512;
        let mut d = vec![0u16; len as usize];
        let default = if unsafe { GetDefaultPrinterW(Some(PWSTR(d.as_mut_ptr())), &mut len) }.as_bool() {
            text(PWSTR(d.as_mut_ptr()))
        } else {
            String::new()
        };
        Ok(unsafe { buf.items::<PRINTER_INFO_2W>(n as usize) }
            .iter()
            .map(|p| {
                let name = text(p.pPrinterName);
                let port = text(p.pPortName);
                PrinterInfo {
                    id: crate::printer_id(&name),
                    is_default: name == default,
                    model: text(p.pDriverName),
                    location: text(p.pLocation),
                    connection: connection(&port).into(),
                    state: state(p.Status, p.Attributes, p.cJobs),
                    name,
                    port,
                }
            })
            .collect())
    }

    fn caps(&self, printer: &str) -> Result<Caps> {
        let p = Printer::open(printer)?;
        let base = self.base(&p, printer, None, &mut vec![])?;
        Ok(p.caps(&base))
    }

    fn caps_with(&self, printer: &str, settings: &Settings, preset: Option<&[u8]>) -> Result<Caps> {
        let p = Printer::open(printer)?;
        let base = self.base(&p, printer, preset, &mut vec![])?;
        Ok(p.caps(&gdi::preview(&p, base, settings)?))
    }

    fn print(&self, req: &PrintRequest<'_>) -> Result<PrintOutcome> {
        let p = Printer::open(req.printer)?;
        if req.format == DocFormat::Raw {
            return self.print_raw(&p, req);
        }
        let mut warnings = Vec::new();
        let base = self.base(&p, req.printer, req.preset, &mut warnings)?;
        gdi::print(&p, base, req, warnings)
    }

    fn spool_state(&self, printer: &str, spool_id: u32) -> Result<SpoolState> {
        let p = Printer::open(printer)?;
        let mut need = 0;
        let mut buf = Buffer::new(0);
        for _ in 0..4 {
            if unsafe { GetJobW(p.handle, spool_id, 1, Some(buf.bytes()), &mut need) }.as_bool() {
                let j = unsafe { &buf.items::<JOB_INFO_1W>(1)[0] };
                let has = |bit: u32| j.Status & bit != 0;
                return Ok(if has(JOB_STATUS_DELETED | JOB_STATUS_DELETING) {
                    SpoolState::Deleted
                } else if has(JOB_STATUS_PRINTED | JOB_STATUS_COMPLETE) {
                    SpoolState::Finished
                } else if has(JOB_STATUS_PAPEROUT) {
                    SpoolState::Active("Out of paper".into())
                } else if has(JOB_STATUS_OFFLINE) {
                    SpoolState::Active("Printer is offline".into())
                } else if has(JOB_STATUS_USER_INTERVENTION | JOB_STATUS_BLOCKED_DEVQ | JOB_STATUS_ERROR) {
                    SpoolState::Active("The printer needs attention".into())
                } else if has(JOB_STATUS_PAUSED) {
                    SpoolState::Active("Paused".into())
                } else {
                    SpoolState::Active(text(j.pStatus))
                });
            }
            let e = unsafe { GetLastError() };
            if need as usize > buf.0.len() * 8 {
                buf = Buffer::new(need);
            } else if e == ERROR_INVALID_PARAMETER {
                // The queue no longer knows it: printed, unless someone
                // removed it by hand, which Windows does not tell.
                return Ok(SpoolState::Finished);
            } else {
                break;
            }
        }
        bail!(last_error("cannot follow the job"))
    }

    fn cancel(&self, printer: &str, spool_id: u32) -> Result<()> {
        let p = Printer::open(printer)?;
        let ok = unsafe { SetJobW(p.handle, spool_id, 0, None, JOB_CONTROL_DELETE) };
        ensure!(ok.as_bool(), last_error("cannot cancel the job"));
        Ok(())
    }

    fn user_defaults(&self, printer: &str) -> Result<Option<Vec<u8>>> {
        Ok(Some(Printer::open(printer)?.driver_default()?.to_bytes()))
    }

    fn set_defaults(&self, printer: &str, data: &[u8]) -> Result<bool> {
        let p = Printer::open(printer)?;
        let d = DevMode::from_bytes(data)
            .filter(|d| p.driver_default().is_ok_and(|own| d.same_driver(&own)))
            .context("these settings belong to another driver")?;
        let file = self.defaults_file(printer);
        let data = d.to_bytes();
        if std::fs::read(&file).is_ok_and(|old| old == data) {
            return Ok(false);
        }
        store::write_atomic(&file, &data)?;
        Ok(true)
    }

    fn watch(&self, changed: Box<dyn Fn() + Send>) -> bool {
        watch(changed)
    }

    fn edit_settings(&self, printer: &str, start: Option<&[u8]>, parent: isize) -> Result<Option<Vec<u8>>> {
        let p = Printer::open(printer)?;
        let own = p.driver_default()?;
        let start = start.and_then(DevMode::from_bytes).filter(|d| d.same_driver(&own)).unwrap_or(own);
        let hwnd = HWND(parent as *mut _);
        Ok(p.document_properties(Some(&start), Some(hwnd))?.map(|d| d.to_bytes()))
    }
}

/// The spooler tells about new, removed and changed printers and about jobs.
pub(crate) fn watch(changed: Box<dyn Fn() + Send>) -> bool {
    let wait = move || {
        loop {
            if let Err(e) = watch_spooler(&*changed) {
                tracing::warn!("the print spooler stopped telling about changes: {e:#}");
            }
            std::thread::sleep(Duration::from_secs(10));
            // Whatever happened in between.
            changed();
        }
    };
    std::thread::Builder::new().name("spooler".into()).stack_size(128 << 10).spawn(wait).is_ok()
}

fn watch_spooler(changed: &dyn Fn()) -> Result<()> {
    struct Watch(HANDLE);
    impl Drop for Watch {
        fn drop(&mut self) {
            let _ = unsafe { FindClosePrinterChangeNotification(self.0) };
        }
    }
    // No name: the print server of this computer, with all its printers.
    let server = Printer::server()?;
    let what = PRINTER_CHANGE_PRINTER | PRINTER_CHANGE_ADD_JOB | PRINTER_CHANGE_SET_JOB | PRINTER_CHANGE_DELETE_JOB;
    let watch = unsafe { FindFirstPrinterChangeNotification(server.handle, what, 0, None) };
    ensure!(!watch.is_invalid(), last_error("cannot watch"));
    let watch = Watch(watch);
    loop {
        ensure!(unsafe { WaitForSingleObject(watch.0, INFINITE) } == WAIT_OBJECT_0, last_error("cannot wait"));
        ensure!(unsafe { FindNextPrinterChangeNotification(watch.0, None, None, None) }.as_bool(), last_error("no further changes"));
        changed();
    }
}

fn connection(port: &str) -> &'static str {
    let p = port.to_uppercase();
    let first = p.split(',').next().unwrap_or_default();
    if first.starts_with("USB") || first.starts_with("DOT4") {
        "usb"
    } else if first.starts_with("PORTPROMPT") || first.starts_with("FILE:") || first.starts_with("NUL") || first.starts_with("XPSPORT") || first.starts_with("SHRFAX") {
        // Asks for a file name on the host's screen, so it cannot be shared.
        "file"
    } else if first.starts_with("LPT") || first.starts_with("COM") {
        "cable"
    } else if first.contains("127.0.0.1") || first.contains("LOCALHOST") || first.starts_with("JAMBATAN_") {
        "local"
    } else {
        "network"
    }
}

fn state(status: u32, attributes: u32, jobs: u32) -> PrinterState {
    let has = |bits: u32| status & bits != 0;
    if has(PRINTER_STATUS_OFFLINE | PRINTER_STATUS_NOT_AVAILABLE | PRINTER_STATUS_SERVER_OFFLINE)
        || attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0
    {
        PrinterState::Offline
    } else if has(PRINTER_STATUS_PAPER_JAM) {
        PrinterState::PaperJam
    } else if has(PRINTER_STATUS_PAPER_OUT) {
        PrinterState::PaperOut
    } else if has(PRINTER_STATUS_PAUSED) {
        PrinterState::Paused
    } else if has(PRINTER_STATUS_ERROR
        | PRINTER_STATUS_DOOR_OPEN
        | PRINTER_STATUS_USER_INTERVENTION
        | PRINTER_STATUS_NO_TONER
        | PRINTER_STATUS_PAPER_PROBLEM
        | PRINTER_STATUS_OUTPUT_BIN_FULL)
    {
        PrinterState::Attention
    } else if has(PRINTER_STATUS_PRINTING | PRINTER_STATUS_PROCESSING | PRINTER_STATUS_BUSY) || jobs > 0 {
        PrinterState::Printing
    } else {
        PrinterState::Ready
    }
}
