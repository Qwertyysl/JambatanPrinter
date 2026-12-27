//! The PrintTicket API of the installed driver.

use super::Printer;
use super::devmode::DevMode;
use ::windows::Win32::Foundation::HGLOBAL;
use ::windows::Win32::Graphics::Printing::PrintTicket::*;
use ::windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use ::windows::Win32::System::Com::*;
use anyhow::{Context, Result, ensure};

struct Com(bool);

impl Com {
    fn start() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub struct Provider {
    handle: HPTPROVIDER,
    // Dropped after the provider is closed.
    _com: Com,
}

impl Drop for Provider {
    fn drop(&mut self) {
        let _ = unsafe { PTCloseProvider(self.handle) };
    }
}

fn stream(text: &str) -> Result<IStream> {
    unsafe {
        let s = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        s.Write(text.as_ptr().cast(), text.len() as u32, None).ok()?;
        s.Seek(0, STREAM_SEEK_SET, None)?;
        Ok(s)
    }
}

fn read(s: &IStream) -> Result<String> {
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    unsafe {
        s.Seek(0, STREAM_SEEK_SET, None)?;
        loop {
            let mut n = 0;
            s.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut n)).ok()?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
    }
    // Drivers may answer in UTF-16.
    if out.starts_with(&[0xff, 0xfe]) {
        let u: Vec<u16> = out[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Ok(String::from_utf16_lossy(&u));
    }
    Ok(String::from_utf8_lossy(out.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&out)).into_owned())
}

impl Provider {
    pub fn open(p: &Printer) -> Result<Self> {
        let com = Com::start();
        let handle = unsafe { PTOpenProvider(p.name(), 1) }.context("this driver has no PrintTicket support")?;
        Ok(Self { handle, _com: com })
    }

    pub fn ticket(&self, d: &DevMode) -> Result<String> {
        let out = stream("")?;
        unsafe { PTConvertDevModeToPrintTicket(self.handle, d.len() as u32, d.as_ptr().cast(), kPTJobScope, &out)? };
        read(&out)
    }

    pub fn capabilities(&self, ticket: &str) -> Result<String> {
        let out = stream("")?;
        unsafe { PTGetPrintCapabilities(self.handle, &stream(ticket)?, &out, None)? };
        read(&out)
    }

    /// Lets the driver merge the changes into the base and settle conflicts.
    pub fn merge(&self, base: &str, delta: &str) -> Result<String> {
        let out = stream("")?;
        unsafe {
            PTMergeAndValidatePrintTicket(self.handle, &stream(base)?, &stream(delta)?, kPTJobScope, &out, None)
                .context("the driver refused these settings")?;
        }
        read(&out)
    }

    pub fn devmode(&self, ticket: &str) -> Result<DevMode> {
        let mut len = 0;
        let mut ptr = std::ptr::null_mut();
        unsafe {
            PTConvertPrintTicketToDevMode(
                self.handle,
                &stream(ticket)?,
                kUserDefaultDevmode,
                kPTJobScope,
                &mut len,
                &mut ptr,
                None,
            )?;
            ensure!(!ptr.is_null(), "the driver returned no settings");
            let d = DevMode::from_bytes(std::slice::from_raw_parts(ptr.cast(), len as usize));
            let _ = PTReleaseMemory(ptr.cast());
            d.context("the driver returned damaged settings")
        }
    }
}
