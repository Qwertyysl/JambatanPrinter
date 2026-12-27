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

/// Shows the window that is open already. Returns false if there is none.
#[cfg(windows)]
fn show() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow};
    use windows::core::w;
    // The class that winit gives its windows.
    let Ok(h) = (unsafe { FindWindowW(w!("Window Class"), w!("Jambatan")) }) else { return false };
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
    true
}

/// For the icon next to the clock.
#[cfg(windows)]
pub fn bring_back() {
    if !show() {
        let _ = crate::background::start_program("window", None);
    }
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
