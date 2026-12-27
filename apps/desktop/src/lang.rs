//! Malay and English texts, side by side where they are used.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// `ms`, `en`, or empty for the system's language.
pub fn set(language: &str) {
    ENGLISH.store(if language.is_empty() { system_is_english() } else { language == "en" }, Ordering::Relaxed);
}

/// Malay unless the system clearly speaks another language.
fn system_is_english() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // Primary languages: Malay 0x3e, Indonesian 0x21.
        let primary = unsafe { GetUserDefaultUILanguage() } & 0x3ff;
        primary != 0x3e && primary != 0x21
    }
    #[cfg(not(windows))]
    {
        let l = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default();
        !l.starts_with("ms") && !l.starts_with("id")
    }
}

pub fn t(malay: &'static str, english: &'static str) -> &'static str {
    if ENGLISH.load(Ordering::Relaxed) { english } else { malay }
}
