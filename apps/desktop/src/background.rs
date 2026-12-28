//! The program that stays when the window is closed. On Windows it shows an
//! icon next to the clock. If the Windows service is there, it only does what
//! a service cannot: read this person's own printer settings.

use crate::api::{Api, user_dir};
use crate::server;
use anyhow::{Context, Result};
#[cfg(windows)]
use {jambatan_engine::Backend, jambatan_node::Hosted};
use serde_json::json;
use std::time::Duration;

/// Whether the icon next to the clock is there, so that the window may go.
#[cfg(windows)]
pub fn has_icon() -> bool {
    std::fs::File::open(user_dir().join("background.lock")).is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Makes sure that the running part runs, and returns the way to it.
pub fn ensure() -> Result<Api> {
    if let Some(a) = Api::find() {
        return Ok(a);
    }
    start_program("background", None)?;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(150));
        if let Some(a) = Api::find() {
            return Ok(a);
        }
    }
    anyhow::bail!("the background part of Jambatan does not start; its log is in {}", user_dir().display())
}

pub fn start_program(what: &str, page: Option<&str>) -> Result<std::process::Child> {
    let mut c = std::process::Command::new(std::env::current_exe()?);
    c.arg(what).args(page).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        // It has to outlive the window.
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    c.spawn().context("cannot start another part of Jambatan")
}

pub fn run() -> Result<()> {
    let dir = user_dir();
    std::fs::create_dir_all(&dir)?;
    let lock = std::fs::File::create(dir.join("background.lock"))?;
    if lock.try_lock().is_err() {
        return Ok(()); // it runs already
    }
    server::log_to(&dir);
    std::thread::spawn(server_when_needed);
    std::thread::spawn(look_after);
    #[cfg(windows)]
    std::thread::spawn(hand_over_settings);
    #[cfg(windows)]
    tray::run()?;
    #[cfg(not(windows))]
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
    #[cfg(windows)]
    Ok(())
}

/// Serves from here if there is no Windows service that does. The two have
/// different keys, so a device that was let in by one is a stranger to the
/// other: the service always goes first, also while it starts.
fn server_when_needed() {
    let mut missing = 0;
    loop {
        missing = if service_at_work() { 0 } else { missing + 1 };
        // Windows starts a service that crashed again within 30 seconds.
        let absent = missing > if service_installed() { 9 } else { 0 };
        if absent && Api::find().is_none() {
            let until_service = async || {
                while !service_at_work() {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            };
            let r = server::serve(&user_dir(), false, until_service);
            if let Err(e) = r {
                tracing::warn!("{e:#}");
            }
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

#[cfg(windows)]
fn service_state() -> Option<windows_service::service::ServiceState> {
    use windows_service::service::ServiceAccess;
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    let all = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).ok()?;
    let ours = all.open_service(crate::service::NAME, ServiceAccess::QUERY_STATUS).ok()?;
    Some(ours.query_status().ok()?.current_state)
}

#[cfg(windows)]
fn service_installed() -> bool {
    service_state().is_some()
}

#[cfg(windows)]
fn service_at_work() -> bool {
    use windows_service::service::ServiceState::*;
    matches!(service_state(), Some(StartPending | Running))
}

#[cfg(not(windows))]
fn service_installed() -> bool {
    false
}

#[cfg(not(windows))]
fn service_at_work() -> bool {
    false
}

/// Opens the window when a new device asks to be let in.
fn look_after() {
    let mut seen: Vec<String> = vec![];
    let mut rev = 0;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let Some(api) = Api::find() else { continue };
        while let Ok(r) = api.call("events.poll", json!({ "since": rev, "timeout_ms": 30_000 })) {
            rev = r["rev"].as_u64().unwrap_or_default();
            let pending: Vec<jambatan_node::Pending> = api.get("host.pending").unwrap_or_default();
            if pending.iter().any(|p| !seen.contains(&p.id)) {
                let _ = start_program("window", Some("share"));
            }
            seen = pending.into_iter().map(|p| p.id).collect();
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// Windows keeps printer settings per person. The service prints with those
/// of whoever uses this computer, so that the paper looks the same as when
/// they print from here. Drivers are asked only when something has changed,
/// because they take memory.
#[cfg(windows)]
fn hand_over_settings() {
    use base64::Engine;
    let own = server::drivers(&user_dir(), false);
    let mut bad: Vec<String> = vec![];
    let mut watch = Changes::new();
    let mut last: Option<(Vec<String>, std::time::Instant)> = None;
    loop {
        let api = Api::find().filter(|a| a.service);
        let printers: Vec<Hosted> = api.as_ref().and_then(|a| a.get("host.printers").ok()).unwrap_or_default();
        let ids: Vec<String> = printers.iter().filter(|p| p.shareable).map(|p| p.info.id.clone()).collect();
        // Also now and then without a reason: the service may have started anew.
        let same = last.as_ref().is_some_and(|(l, at)| *l == ids && at.elapsed() < Duration::from_secs(600));
        if (watch.happened() || !same) && !ids.is_empty() {
            for p in printers.iter().filter(|p| p.shareable && !bad.contains(&p.info.name)).cloned().collect::<Vec<_>>() {
                let given = own.user_defaults(&p.info.name).and_then(|d| {
                    let (Some(d), Some(api)) = (d, &api) else { return Ok(json!(null)) };
                    let data = base64::prelude::BASE64_STANDARD.encode(d);
                    api.call("host.defaults_set", json!({ "printer_id": p.info.id, "data": data }))
                });
                if let Err(e) = given {
                    tracing::warn!("settings of {} not handed over: {e:#}", p.info.name);
                    bad.push(p.info.name);
                }
            }
            last = Some((ids, std::time::Instant::now()));
            // Reading them can write there too.
            watch.happened();
        }
        std::thread::sleep(Duration::from_secs(20));
    }
}

/// Tells whether this person's printer settings have changed.
#[cfg(windows)]
struct Changes {
    key: windows::Win32::System::Registry::HKEY,
    event: windows::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl Changes {
    fn new() -> Self {
        use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, RegOpenKeyExW};
        use windows::Win32::System::Threading::CreateEventW;
        let mut key = HKEY::default();
        // Without them only the look every ten minutes stays.
        let event = unsafe {
            let _ = RegOpenKeyExW(HKEY_CURRENT_USER, windows::core::w!("Printers"), None, KEY_NOTIFY, &mut key);
            CreateEventW(None, false, false, None).unwrap_or_default()
        };
        let c = Self { key, event };
        c.wait();
        c
    }

    fn wait(&self) {
        use windows::Win32::System::Registry::{REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, RegNotifyChangeKeyValue};
        let what = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        let _ = unsafe { RegNotifyChangeKeyValue(self.key, true, what, Some(self.event), true) };
    }

    fn happened(&mut self) -> bool {
        use windows::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
        let yes = unsafe { WaitForSingleObject(self.event, 0) } == WAIT_OBJECT_0;
        if yes {
            self.wait();
        }
        yes
    }
}

#[cfg(windows)]
mod tray {
    use super::start_program;
    use crate::lang::{self, t};
    use anyhow::Result;
    use std::sync::Arc;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG, TranslateMessage};

    pub fn run() -> Result<()> {
        lang::set("");
        let png = image::load_from_memory(include_bytes!("../assets/icon.png"))?.to_rgba8();
        let small = image::imageops::resize(&png, 32, 32, image::imageops::FilterType::Lanczos3);
        let menu = Menu::new();
        let open = MenuItem::with_id("open", t("Buka Jambatan", "Open Jambatan"), true, None);
        let jobs = MenuItem::with_id("jobs", t("Kerja cetak", "Print jobs"), true, None);
        let quit = MenuItem::with_id("quit", t("Keluar", "Quit"), true, None);
        menu.append_items(&[&open, &jobs, &PredefinedMenuItem::separator(), &quit])?;
        let _icon = TrayIconBuilder::new()
            .with_tooltip("Jambatan")
            .with_icon(Icon::from_rgba(small.into_raw(), 32, 32)?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        MenuEvent::set_event_handler(Some(Arc::new(|e: MenuEvent| match e.id.0.as_str() {
            "quit" => std::process::exit(0),
            "open" => crate::ui::bring_back(),
            page => drop(start_program("window", Some(page))),
        })));
        TrayIconEvent::set_event_handler(Some(|e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                crate::ui::bring_back();
            }
        }));
        let mut m = MSG::default();
        while unsafe { GetMessageW(&mut m, None, 0, 0) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        Ok(())
    }
}
