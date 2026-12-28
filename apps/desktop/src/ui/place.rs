//! One window at a time. Minimised or closed it takes no memory at all: it
//! ends, and the icon next to the clock brings it back as it was.

use super::Page;
use crate::api::user_dir;
use jambatan_core::store;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// How the window looked last.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub page: Page,
    pub size: Option<(f32, f32)>,
}

impl Place {
    fn file() -> PathBuf {
        user_dir().join("window.json")
    }

    pub fn load() -> Self {
        store::read_json(&Self::file()).ok().flatten().unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = store::write_json(&Self::file(), self);
    }
}

#[cfg(windows)]
fn wish() -> PathBuf {
    user_dir().join("window.wish")
}

/// What another start of the program wants this window to show.
#[cfg(windows)]
pub fn take_wish() -> Option<String> {
    let w = std::fs::read_to_string(wish()).ok()?;
    let _ = std::fs::remove_file(wish());
    Some(w)
}

#[cfg(windows)]
use windows::{
    Win32::{Foundation::HWND, UI::WindowsAndMessaging as wm},
    core::{PCWSTR, w},
};

#[cfg(windows)]
const TITLE: PCWSTR = w!("Jambatan");
/// The title while the window is on its way out, so that nobody shows it.
#[cfg(windows)]
const LEAVING: PCWSTR = w!("Jambatan -");

/// The window with this title; the class is the one that winit gives.
#[cfg(windows)]
fn find(title: PCWSTR) -> Option<HWND> {
    unsafe { wm::FindWindowW(w!("Window Class"), title) }.ok()
}

/// Shows the window that is open already. Returns false if there is none that
/// stays.
#[cfg(windows)]
fn show() -> bool {
    let Some(h) = find(TITLE) else { return false };
    unsafe {
        if wm::IsIconic(h).as_bool() {
            let _ = wm::ShowWindow(h, wm::SW_RESTORE);
        }
        let _ = wm::SetForegroundWindow(h);
    }
    find(TITLE) == Some(h)
}

/// Before the minimised window ends. Returns false if somebody has just
/// brought it back. `show` restores and then looks at the title, this changes
/// the title and then looks whether it was restored: one of them notices.
#[cfg(windows)]
pub fn leave() -> bool {
    let Some(h) = find(TITLE) else { return true };
    unsafe {
        let _ = wm::SetWindowTextW(h, LEAVING);
        if wm::IsIconic(h).as_bool() {
            return true;
        }
        let _ = wm::SetWindowTextW(h, TITLE);
    }
    false
}

/// When the window closes for any other reason.
#[cfg(windows)]
pub fn closes() {
    if let Some(h) = find(TITLE) {
        let _ = unsafe { wm::SetWindowTextW(h, LEAVING) };
    }
}

/// For the icon next to the clock. However often it is clicked, one program
/// is started, and it waits for the one that may still be on its way out.
#[cfg(windows)]
pub fn bring_back() {
    static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if show() {
        return;
    }
    std::thread::spawn(|| {
        let Ok(_one) = STARTING.try_lock() else { return };
        let Ok(mut new) = crate::background::start_program("window", None) else { return };
        while !show() && matches!(new.try_wait(), Ok(None)) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
}

/// Becomes the only window, or hands `what` to the one that is there and
/// returns `None`.
#[cfg(windows)]
pub fn only_one(what: &str) -> Option<std::fs::File> {
    let _ = std::fs::create_dir_all(user_dir());
    let lock = std::fs::File::create(user_dir().join("window.lock")).ok()?;
    // The other one may be on its way in or out.
    for _ in 0..50 {
        if lock.try_lock().is_ok() {
            return Some(lock);
        }
        if !what.is_empty() {
            let _ = std::fs::write(wish(), what);
        }
        if show() {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    None
}
