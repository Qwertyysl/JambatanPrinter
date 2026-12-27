//! Turns documents into paper: reads documents, asks the driver what it can
//! do, applies settings and prints.

pub mod isolated;
pub mod layout;
pub mod pwg;
pub mod render;
pub mod virtual_printer;

#[cfg(unix)]
pub mod cups;
#[cfg(any(unix, test))]
pub mod ppd;
#[cfg(any(windows, test))]
pub mod ticket;
#[cfg(windows)]
pub mod windows;

use anyhow::Result;
use jambatan_core::{Caps, DocFormat, PrinterInfo, Settings};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The boundary between Jambatan and an operating system's print system.
///
/// Calls may block for seconds, or end the process if a driver crashes. See
/// [`isolated`]. Calls block; never call them from an async task directly.
/// Printers are addressed by their system name.
pub trait Backend: Send + Sync {
    fn list(&self) -> Result<Vec<PrinterInfo>>;
    fn caps(&self, printer: &str) -> Result<Caps>;
    /// The same with these settings chosen: `default` becomes what the driver
    /// makes of them, and what does not go with them is marked.
    fn caps_with(&self, printer: &str, _settings: &Settings, _preset: Option<&[u8]>) -> Result<Caps> {
        self.caps(printer)
    }
    fn print(&self, req: &PrintRequest<'_>) -> Result<PrintOutcome>;
    fn spool_state(&self, printer: &str, spool_id: u32) -> Result<SpoolState>;
    fn cancel(&self, printer: &str, spool_id: u32) -> Result<()>;

    /// The driver settings of the person who is logged in. A service cannot
    /// see them, so the desktop window reads them and hands them over with
    /// [`Backend::set_defaults`].
    fn user_defaults(&self, _printer: &str) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }

    /// Makes these settings the starting point of every job. Returns whether
    /// anything changed.
    fn set_defaults(&self, _printer: &str, _data: &[u8]) -> Result<bool> {
        Ok(false)
    }

    /// Calls `changed` whenever the system says that something about the
    /// printers is different. Returns false if the system does not tell, so
    /// that it has to be asked.
    fn watch(&self, _changed: Box<dyn Fn() + Send>) -> bool {
        false
    }

    /// Opens the driver's own settings window and returns what was chosen, or
    /// `None` if it was closed without saving. `parent` is a window handle.
    fn edit_settings(&self, _printer: &str, _start: Option<&[u8]>, _parent: isize) -> Result<Option<Vec<u8>>> {
        anyhow::bail!("this system has no driver settings window")
    }
}

pub struct PrintRequest<'a> {
    pub printer: &'a str,
    pub document: &'a Path,
    pub format: DocFormat,
    pub doc_name: &'a str,
    pub settings: &'a Settings,
    /// Driver settings saved on the host, as made by [`Backend`]'s platform.
    pub preset: Option<&'a [u8]>,
    /// Write to a file instead of the printer's port. Used by tests.
    pub output: Option<PathBuf>,
    pub cancelled: &'a AtomicBool,
}

impl PrintRequest<'_> {
    pub fn check_cancelled(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(Cancelled.into());
        }
        Ok(())
    }
}

/// Returned by [`Backend::print`] when the job was cancelled on request.
#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}
impl std::error::Error for Cancelled {}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PrintOutcome {
    /// Number of the job in the system's own queue, to follow it there.
    pub spool_id: Option<u32>,
    /// What the driver changed or refused.
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SpoolState {
    /// Still in the queue. The text says what it waits for, if anything.
    Active(String),
    /// Left the queue, or marked as printed.
    Finished,
    Deleted,
}

/// A stable identifier for a printer, derived from its system name.
pub fn printer_id(name: &str) -> String {
    blake3::hash(name.as_bytes()).to_hex()[..32].to_string()
}

/// [`Backend::watch`] for the printers of this system. No driver takes part.
pub fn watch_system(changed: Box<dyn Fn() + Send>) -> bool {
    #[cfg(windows)]
    return windows::watch(changed);
    #[cfg(unix)]
    {
        drop(changed);
        false
    }
}

/// The backend for the system this program runs on.
///
/// `state_dir` keeps driver settings between restarts. `as_service` is true
/// when running without a user session.
pub fn system_backend(state_dir: &Path, as_service: bool) -> Box<dyn Backend> {
    #[cfg(windows)]
    return Box::new(windows::WindowsBackend::new(state_dir.to_path_buf(), as_service));
    #[cfg(unix)]
    {
        let _ = (state_dir, as_service);
        Box::new(cups::CupsBackend::default())
    }
}
